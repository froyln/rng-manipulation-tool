//! Presentation for standard searches; requests and artifact guards stay in App.
use super::{
    coordinate_preview, focus, panel, App, Draft, Message, MobRow, ACCENT, BG, CAUTION,
    CAUTION_BG, INK, LINE, MUTED, RAISED, SELECTED, SOFT, SURFACE,
};
use iced::{
    widget::{self, button, column, container, row, scrollable, text},
    Color, Element, Fill,
};

#[derive(Debug, PartialEq, Eq)]
enum Readiness {
    NoSearch,
    Exploring,
    Incomplete,
    NoMatches,
    Stale,
    Checking,
    NotAccepted,
    NeedsPreparation,
    Busy,
    Ready,
}

#[derive(Debug)]
pub(super) struct BatchCounts {
    pub visited: usize,
    pub total: usize,
    pub found: usize,
    pub accepted: usize,
    pub rejected: usize,
    pub errors: usize,
    pub pending: usize,
}

fn readiness(draft: &Draft, busy: bool, searching: bool, preparing: bool) -> Readiness {
    if draft.dirty && (draft.batch.is_some() || draft.result.is_some()) {
        return Readiness::Stale;
    }
    if draft.can_export() {
        return if busy { Readiness::Busy } else { Readiness::Ready };
    }
    let Some(batch) = &draft.batch else { return Readiness::NoSearch };
    match batch.selected.as_ref().and_then(|id| batch.rows.get(id)) {
        Some(row) if row.status == "checking" => Readiness::Checking,
        Some(row) if row.status == "accepted" && (searching || preparing) => Readiness::Checking,
        Some(row) if row.status == "accepted" => Readiness::NeedsPreparation,
        Some(_) => Readiness::NotAccepted,
        None if batch.complete => Readiness::NoMatches,
        None if searching => Readiness::Exploring,
        None => Readiness::Incomplete,
    }
}

impl Readiness {
    fn label(&self) -> &'static str {
        match self {
            Self::NoSearch => "No search yet",
            Self::Exploring => "Search in progress",
            Self::Incomplete => "Search incomplete",
            Self::NoMatches => "No accepted locations",
            Self::Stale => "Stale · settings changed",
            Self::Checking => "Selected check in progress",
            Self::NotAccepted => "Selected location not accepted",
            Self::NeedsPreparation => "Exact export not prepared",
            Self::Busy => "Prepared · action in progress",
            Self::Ready => "Ready to export",
        }
    }

    fn detail(&self) -> &'static str {
        match self {
            Self::NoSearch => "Enter a world seed in Setup, then find candidates.",
            Self::Exploring => "Accepted locations appear as their checks finish.",
            Self::Incomplete => "No selected export is available. Completed rows, if any, remain in the comparison.",
            Self::NoMatches => "No location passed this run's checks. See the comparison for rejected checks and errors.",
            Self::Stale => "Previous run only. Search again before preparing or exporting files.",
            Self::Checking => "Export waits for the exact selection's files and for the current action to finish.",
            Self::NotAccepted => "This location has no export. Choose an accepted row in the comparison.",
            Self::NeedsPreparation => "Prepare this exact location and recheck its terrain before exporting.",
            Self::Busy => "This selection is prepared. Finish the current action before exporting again.",
            Self::Ready => "The exact selection is prepared. Choose a folder to export its files.",
        }
    }
}

fn block(color: Color, edge: Color) -> container::Style {
    container::Style {
        background: Some(color.into()),
        border: iced::Border { color: edge, width: 1.0, radius: 7.0.into() },
        ..Default::default()
    }
}

fn quiet(selected: bool, status: button::Status) -> button::Style {
    let disabled = status == button::Status::Disabled;
    let active = matches!(status, button::Status::Hovered | button::Status::Pressed);
    button::Style {
        background: Some(if selected || active { SELECTED } else { RAISED }.into()),
        text_color: if disabled { MUTED } else if selected || active { ACCENT } else { INK },
        border: iced::Border {
            color: if selected || active { ACCENT } else if disabled { SOFT } else { LINE },
            width: 1.0, radius: 7.0.into(),
        },
        ..Default::default()
    }
}

fn control<'a>(label: &'a str, id: impl Into<widget::Id>, message: Message, enabled: bool, selected: bool) -> Element<'a, Message> {
    focus::wrap(
        button(text(label).size(13)).padding([8, 11])
            .on_press_maybe(enabled.then_some(message.clone()))
            .style(move |_, status| quiet(selected, status)),
        id,
        if enabled { focus::activate(message) } else { vec![] },
    )
}

fn note(label: impl Into<String>) -> Element<'static, Message> {
    container(text(label.into()).size(12).color(CAUTION))
        .width(Fill).padding(9).style(|_| block(CAUTION_BG, CAUTION)).into()
}

fn metric(count: usize, label: &'static str) -> Element<'static, Message> {
    container(column![text(count.to_string()).size(21).font(iced::Font::MONOSPACE), text(label).size(12).color(MUTED)].spacing(2))
        .width(Fill).padding(7).style(|_| block(BG, SOFT)).into()
}

fn pane<'a>(id: &'static str, content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    container(scrollable(container(content).width(Fill).padding(14)).id(id).height(Fill))
        .width(Fill).style(panel).clip(true).into()
}

fn distance(row: &MobRow) -> f64 {
    (row.distance_squared_quarters as f64).sqrt() / 2.0
}

fn estimate(row: &MobRow) -> Option<String> {
    row.output_spawn_units.map(|units| format!("{:.2} mobs / first-chunk sweep", units as f64 / 64.0))
}

fn terrain(row: &MobRow) -> String {
    if row.status != "accepted" {
        match row.status.as_str() {
            "checking" => "Checking terrain",
            "rejected" => "Rejected",
            "error" => "Check error",
            _ => "Unchecked",
        }.into()
    } else if row.clearance_blocks == 0 {
        "Clear scanned terrain".into()
    } else {
        format!("Clear {} terrain blocks", row.clearance_blocks)
    }
}

impl App {
    fn workbench_setup(&self) -> Element<'_, Message> {
        column![
            text("Setup").size(21),
            text("World & server · shared across standard modes").size(12).color(MUTED),
            self.field("seed", "World creation seed"),
            self.field("view", "Server view distance (chunks)"),
            row![self.field("x", "Near block X"), self.field("z", "Near block Z")].spacing(10),
            self.settings(),
        ].spacing(14).into()
    }

    fn workbench_comparison(&self) -> Element<'_, Message> {
        let d = &self.drafts[self.mode];
        let mut list = column![text("Candidate comparison").size(21)].spacing(10);
        let Some(b) = &d.batch else {
            return list.push(text("No search yet").color(ACCENT))
                .push(text("Set up your inputs, then find candidates. Checked locations will appear here.").size(13).color(MUTED)).into();
        };
        let running = self.worker.is_some() && self.active_batch;
        let run_status = if d.dirty { "Stale · previous run" }
            else if self.cancelling.is_some() && running { "Cancelling…" }
            else if b.complete { "Completed run" }
            else if running && b.enumeration_fraction < 1.0 { "Searching · order provisional" }
            else if running { "Checking · order provisional" }
            else { "Incomplete run" };
        list = list.push(text(run_status).size(14).color(if d.dirty { CAUTION } else { ACCENT }));
        let val = |key: &str| b.values[key].as_str().unwrap_or("—");
        list = list.push(text(format!("Near X {} / Z {} · view {} · radius {}", val("x"), val("z"), val("view"), val("radius"))).size(12).color(MUTED));
        if self.mode == 0 {
            list = list.push(text(format!("{} · players {}–{} · minimum Y bound {}", val("mob"), val("players_min"), val("players_max"), val("bound"))).size(12).color(MUTED));
        }
        list = list.push(text(format!("Seed {} · clearance cap {} blocks", val("seed"), val("max_clearance"))).size(12).color(MUTED));
        if let Some(c) = &b.counts {
            list = list.push(row![metric(c.accepted + c.rejected + c.errors, "Checked"), metric(c.accepted, "Accepted"), metric(c.rejected, "Rejected")].spacing(7))
                .push(text(format!("{}/{} regions · {} found · {} errors · {} pending", c.visited, c.total, c.found, c.errors, c.pending)).size(12).color(MUTED));
        }
        if !b.complete {
            let (label, fraction) = if b.enumeration_fraction < 1.0 { ("Search area", b.enumeration_fraction) } else { ("Location checks", b.checks_fraction) };
            list = list.push(text(format!("{label}: {:.0}% complete · {:.0}% remaining", fraction * 100.0, (1.0 - fraction) * 100.0)).size(12))
                .push(widget::progress_bar(0.0..=1.0, fraction).girth(7));
        }
        if self.mode == 0 {
            list = list.push(text("Clear terrain first, then highest known conditional output and exact horizontal AFK distance. Output is not a production rate.").size(12).color(MUTED));
        } else {
            list = list.push(text("Clear terrain first, then nearest horizontal player distance and stable region/height order. Production is unknown.").size(12).color(MUTED))
                .push(text(if self.mode == 3 {
                    "First RNG match per region; five grid heights (Y 64–192, step 32)."
                } else { "First RNG match per region; six grid heights (Y 64–224, step 32)." }).size(12).color(MUTED));
        }
        if let Some(id) = b.best() {
            let best = &b.rows[id];
            list = list.push(text(format!("{}: {id}", if b.complete { "First ranked" } else { "First ranked so far" })).size(13).color(ACCENT));
            if let Some(units) = best.output_spawn_units {
                let ties = b.rows.values().filter(|row| row.status == "accepted" && (row.clearance_blocks > 0) == (best.clearance_blocks > 0) && row.output_spawn_units == Some(units)).count();
                if ties > 1 {
                    list = list.push(text(format!("{ties} tie on modeled output in this terrain group; distance, then stable coordinate/bound order breaks ties.")).size(12).color(MUTED));
                }
            }
        } else {
            list = list.push(text(if b.complete && b.counts.as_ref().is_some_and(|c| c.found == 0) { "No RNG matches in the requested range." }
                else if b.complete { "No location passed the checks." }
                else if running { "Accepted locations appear as checks finish." }
                else { "No accepted locations in this incomplete run." }).size(13));
        }
        list = list.push(control(if b.show_failures { "Back to accepted locations" } else { "Rejected checks & errors" },
            "mob-failures", Message::MobFailures, true, b.show_failures));
        let visible = b.visible_ids();
        let page = b.page.min(visible.len().saturating_sub(1) / 30);
        let start = page * 30;
        let end = (start + 30).min(visible.len());
        let page_controls = row![
            control("Previous", "mob-previous", Message::MobPage(-1), page > 0, false),
            text(format!("{}–{end} / {}", if visible.is_empty() { 0 } else { start + 1 }, visible.len())).size(12).color(MUTED),
            control("More", "mob-more", Message::MobPage(1), end < visible.len(), false),
        ].spacing(8).align_y(iced::Alignment::Center).wrap();
        if visible.is_empty() {
            return if b.show_failures { list.push(text("No rejected checks or scanner errors to show.").size(13)).into() } else { list.into() };
        }
        list = list.push(text(if b.show_failures { "Rejected locations & scanner errors" } else { "Ranked locations · use ↑ / ↓ on a focused row" }).size(12).color(MUTED));
        let enabled = !d.dirty && self.cancelling.is_none() && (!self.busy() || self.active_batch);
        let mut rows = widget::keyed::Column::new().spacing(7);
        for (index, id) in visible.iter().enumerate().take(end).skip(start) {
            let c = &b.rows[*id];
            let selected = b.selected.as_ref() == Some(*id);
            let label = format!("{}{}. Region {}, {} · {} {}",
                if selected { "Selected · " } else { "" }, index + 1, c.region[0], c.region[1],
                if self.mode == 0 { "Y bound" } else { "Y shift" }, c.bound);
            let mut summary = column![text(label).size(13), text(format!("{} · {:.2} blocks", terrain(c), distance(c))).size(12)].spacing(4);
            if b.show_failures {
                summary = summary.push(text(&c.reason).size(12));
            } else {
                if self.mode == 0 {
                    summary = summary.push(text(estimate(c).unwrap_or_else(|| "Output estimate unavailable".into())).size(12));
                }
                summary = summary.push(text(format!("Player / AFK  {}, {}, {}", c.player[0], c.player[1], c.player[2])).size(12));
            }
            let message = Message::SelectMob((*id).clone());
            let mut keys = if enabled { focus::activate(message.clone()) } else { vec![] };
            if enabled {
                use iced::keyboard::{key::Named, Key};
                if index > 0 { keys.push((Key::Named(Named::ArrowUp), Message::SelectMob(visible[index - 1].clone()))); }
                if index + 1 < visible.len() { keys.push((Key::Named(Named::ArrowDown), Message::SelectMob(visible[index + 1].clone()))); }
            }
            rows = rows.push((c.region[0], c.region[1], c.bound), focus::wrap(
                button(summary).padding(9).width(Fill).on_press_maybe(enabled.then_some(message))
                    .style(move |_, status| quiet(selected, status)),
                format!("mob-{id}"), keys,
            ));
        }
        list.push(rows).push(page_controls).into()
    }

    fn workbench_inspector(&self, wide: bool) -> Element<'_, Message> {
        let d = &self.drafts[self.mode];
        let selected = d.batch.as_ref().and_then(|b| b.selected.as_ref().and_then(|id| b.rows.get(id)));
        let state = self.workbench_readiness();
        let mut exact = column![text(state.label()).size(15).color(if state == Readiness::Stale { CAUTION } else { ACCENT }),
            text(state.detail()).size(12).color(MUTED)].spacing(6);
        if state == Readiness::NeedsPreparation {
            if let Some(selected) = selected {
                exact = exact.push(self.action(8, "Prepare export", Message::SelectMob(selected.id.clone()), !self.busy(), true));
            }
        } else if state == Readiness::Ready {
            exact = exact.push(self.action(9, "Export files…", Message::Browse(true), true, true));
        }
        let mut details = column![text("Selected candidate").size(21)].spacing(11);
        if let Some(c) = selected {
            details = details.push(text(format!("Region {}, {} · {} {}", c.region[0], c.region[1],
                if self.mode == 0 { "Y bound" } else { "Y shift" }, c.bound)).size(16));
        }
        details = details.push(container(exact).width(Fill).padding(10).style(|_| block(SELECTED, SOFT)));
        if let Some(c) = selected {
            details = details.push(text(format!("{} · {:.2} blocks horizontal distance", terrain(c), distance(c))).size(13));
            if self.mode == 0 {
                details = details.push(text(estimate(c).unwrap_or_else(|| "Output estimate unavailable".into())).size(16));
                if c.output_spawn_units.is_some() {
                    details = details.push(text("Conditional estimate: Hard, time 6000, fresh empty normal-biome floors. Not farm output per hour.").size(12).color(MUTED));
                }
            }
            if !c.reason.is_empty() {
                details = details.push(text(&c.reason).size(12).color(MUTED));
            }
            let missing = |label| d.result.as_ref().is_none_or(|result| {
                !result.coordinates.iter().any(|point| point.label == label)
            });
            if missing("Player / AFK") {
                details = details.push(text(format!("Player / AFK · X Y Z\n{}  {}  {}",
                    c.player[0], c.player[1], c.player[2])).size(12).font(iced::Font::MONOSPACE));
            }
            let target = match self.mode {
                0 => "First conditional target",
                2 => "First golem spawn",
                _ => "Representative position",
            };
            if missing(target) {
                details = details.push(text(format!("{target} · X Y Z\n{}  {}  {}",
                    c.target[0], c.target[1], c.target[2])).size(12).font(iced::Font::MONOSPACE));
            }
        }
        if let Some(result) = &d.result {
            for (index, point) in result.coordinates.iter().enumerate() {
                details = details.push(row![
                    column![text(&point.label).size(12).color(MUTED),
                        text(format!("X {}  Y {}  Z {}", point.xyz[0], point.xyz[1], point.xyz[2])).font(iced::Font::MONOSPACE).size(13)]
                        .width(Fill).spacing(4),
                    control("Copy", format!("copy-coordinate-{index}"), Message::Copy(point.xyz.join(", ")), true, false),
                ].align_y(iced::Alignment::Center).spacing(8));
            }
            if wide || d.plan_open {
                details = details.push(container(column![text("Coordinate preview · top view").size(13).color(ACCENT),
                    text(coordinate_preview(&result.coordinates)).size(11).font(iced::Font::MONOSPACE)].spacing(6))
                    .width(Fill).padding(8).style(|_| block(BG, SOFT)));
            }
            details = details.push(text("Build requirements").size(16));
            for line in result.plan.lines().filter(|line| line.starts_with("Generated cleanup:") || line.starts_with("Predicted random-tick removal positions:")) {
                details = details.push(text(line).size(13).color(CAUTION));
            }
            for requirement in &result.requirements {
                details = details.push(text(requirement).size(13));
            }
            if result.requirements.is_empty() {
                details = details.push(text("Review the complete plan for clearance, startup and collection requirements.").size(13));
            }
            details = details.push(note("Terrain checks cover base generation, not all population features or chunk history. Survival operation and sustained rates are not established."))
                .push(self.action(6, if d.plan_open { "▾ Complete plan" } else { "▸ Complete plan" }, Message::Plan, true, false));
            if d.plan_open {
                details = details.push(text(result.plan.chars().take(24000).collect::<String>()).size(13).font(iced::Font::MONOSPACE));
                if result.plan.chars().count() > 24000 {
                    details = details.push(text("Plan preview limited to 24000 characters. Export includes the complete coordinate inventory.").size(12));
                }
            }
        }
        details.into()
    }

    fn workbench_readiness(&self) -> Readiness {
        let working = self.worker.is_some();
        readiness(&self.drafts[self.mode], self.busy(), working && self.active_batch, working && self.active_prepare)
    }

    pub(super) fn workbench_layout<'a>(&'a self, size: iced::Size, header: Element<'a, Message>) -> Element<'a, Message> {
        let wide = size.width >= 1000.0;
        let short = size.height < 560.0;
        let inset = if short { 8 } else { 18 };
        let mut body = column![].spacing(if short { 5 } else { 11 });
        if !short {
            body = body.push(text("CANDIDATE WORKBENCH").size(12).font(iced::Font::MONOSPACE).color(ACCENT))
                .push(text(match self.mode { 0 => "Find a mob build site", 1 => "Find a Fortune mining site", 2 => "Find an iron farm site", _ => "Find a gold farm site" }).size(29));
        }
        if !wide {
            let mut navigation = row![].spacing(6);
            for (step, label) in ["Setup", "Compare", "Inspect"].into_iter().enumerate() {
                navigation = navigation.push(control(label, format!("workflow-{step}"), Message::Workflow(step), true, step == self.workflow));
            }
            body = body.push(navigation.wrap());
            if self.workflow == 1 && self.drafts[self.mode].batch.is_some() {
                let state = self.workbench_readiness();
                body = body.push(text(format!("Inspect · {}", state.label())).size(12)
                    .color(if state == Readiness::Stale { CAUTION } else { ACCENT }));
            }
        }
        if let Some(error) = &self.error {
            // Keep long worker diagnostics scrollable inside the active content below.
            if wide {
                body = body.push(scrollable(note(error.clone())).height(54));
            }
        }
        if wide {
            body = body.push(row![
                container(pane("workbench-setup", self.workbench_setup())).width(274),
                pane("workbench-comparison", self.workbench_comparison()),
                pane("workbench-inspector", self.workbench_inspector(true)),
            ].spacing(12).height(Fill));
        } else {
            let mut section = column![].spacing(10);
            if let Some(error) = &self.error {
                section = section.push(note(error.clone()));
            }
            let active = match self.workflow {
                0 => self.workbench_setup(),
                1 => self.workbench_comparison(),
                _ => self.workbench_inspector(false),
            };
            body = body.push(pane("workbench-section", section.push(active)));
        }
        let mut status = self.stage.clone();
        if self.worker.is_some() {
            status.push_str(&format!(" · {}s", self.started.elapsed().as_secs()));
        }
        let narrow_footer = size.width < 680.0;
        let search = self.search_action(if narrow_footer { "Find" } else { "Find candidates" }, true);
        let footer = if narrow_footer {
            column![container(text(status).size(11).color(MUTED)).max_height(27).clip(true),
                row![search, self.motion_controls()].spacing(5).align_y(iced::Alignment::Center)].spacing(4)
        } else {
            column![row![search, text(status).size(12).color(MUTED).width(Fill), self.motion_controls()]
                .spacing(12).align_y(iced::Alignment::Center)]
        };
        column![header,
            container(container(body).width(Fill).max_width(1410)).center_x(Fill).padding(inset).height(Fill),
            container(footer).width(Fill).padding([5, inset]).style(|_| block(SURFACE, SOFT)),
        ].into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Candidate, MobBatch};
    use serde_json::json;
    use std::{collections::BTreeMap, path::PathBuf};

    fn batch() -> MobBatch {
        MobBatch {
            id: "1".into(), fingerprint: "settings".into(), values: json!({}),
            rows: BTreeMap::new(), order: vec![], selected: None, page: 0,
            complete: false, counts: None, enumeration_fraction: 0.0,
            checks_fraction: 0.0, selection_locked: false, show_failures: false,
        }
    }

    #[test]
    fn workbench_distinguishes_empty_search_states() {
        let mut d = Draft::new(0);
        d.dirty = true;
        assert_eq!(readiness(&d, false, false, false), Readiness::NoSearch);
        d.dirty = false;
        d.batch = Some(batch());
        assert_eq!(readiness(&d, true, true, false), Readiness::Exploring);
        assert_eq!(readiness(&d, false, false, false), Readiness::Incomplete);
        d.batch.as_mut().unwrap().complete = true;
        assert_eq!(readiness(&d, false, false, false), Readiness::NoMatches);
        d.dirty = true;
        assert_eq!(readiness(&d, false, false, false), Readiness::Stale);
        assert!(!d.can_export());
    }

    #[test]
    fn workbench_explains_exact_selection_export_guard() {
        let mut d = Draft::new(0);
        let mut b = batch();
        b.rows.insert("selected".into(), MobRow {
            id: "selected".into(), region: [2, 1], bound: 224,
            player: [2616.5, 175.0, 1032.5], target: [2582, 174, 1100],
            distance_squared_quarters: 0, output_spawn_units: Some(160), clearance_blocks: 0,
            status: "checking".into(), reason: String::new(),
        });
        b.selected = Some("selected".into());
        d.batch = Some(b);
        assert_eq!(readiness(&d, true, true, false), Readiness::Checking);
        let set_status = |d: &mut Draft, status: &str| {
            d.batch.as_mut().unwrap().rows.get_mut("selected").unwrap().status = status.into();
        };
        set_status(&mut d, "rejected");
        assert_eq!(readiness(&d, false, false, false), Readiness::NotAccepted);
        set_status(&mut d, "accepted");
        assert_eq!(readiness(&d, true, false, true), Readiness::Checking);
        assert_eq!(readiness(&d, false, false, false), Readiness::NeedsPreparation);
        assert_eq!(readiness(&d, true, false, false), Readiness::NeedsPreparation);
        assert!(!d.can_export());
        d.result = Some(Candidate {
            expected_sha256: None,
            plan: String::new(), coordinates: vec![], requirements: vec![], region: vec![],
            index: 0, directory: PathBuf::new(),
        });
        assert_eq!(readiness(&d, true, false, false), Readiness::Busy);
        assert_eq!(readiness(&d, false, false, false), Readiness::Ready);
        assert!(d.can_export());
        d.dirty = true;
        assert_eq!(readiness(&d, false, false, false), Readiness::Stale);
        assert!(!d.can_export());
    }
}
