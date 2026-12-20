use super::*;
pub(super) fn prepare(layout: &Layout, mut plan: String) -> String {
    if let Mode::Gold { scheduled, .. } = layout.mode {
        let origin = detector::origin(layout);
        let bounds = format!(
            "Autosave detector approximate bounds: {}, {}, {} to {}, {}, {}",
            origin.0,
            origin.1,
            origin.2,
            origin.0 + 15,
            origin.1 + 12,
            origin.2 + 21
        );
        plan = plan
            .split_inclusive('\n')
            .map(|line| {
                if line.starts_with("Autosave detector approximate bounds:") {
                    format!("{bounds}\n")
                } else {
                    line.to_owned()
                }
            })
            .collect();
        if !plan.contains("Autosave detector schematic:") {
            plan.push_str(&format!("\nAutosave detector schematic: autosave-detector.schematic\nPlacement minimum corner (local 0,0,0): {}, {}, {}\n",origin.0,origin.1,origin.2));
        }

        plan.push_str("\nSHARED COMMAND SAND DETECTOR\nLeave the single AFK lever ON after starting. Existing conditional RNG call-count and reset-phase requirements still apply; detector pulses alone do not establish the predicted RNG outcome.\n");
        if !scheduled {
            plan.push_str("The historical xcom-original-grid.schematic output name contains the derived grid with its obsolete detector removed; the source reference is preserved.\n");
            plan.push_str("MANUAL/EXACT CALIBRATION: repeated detector outputs do not install the entered advance count. The selected conditional portal-roll alignment is not verified by these automatic-cycle trials.\n");
            plan=plan.replace("A prepared first lever window has been reproduced in a disposable vanilla server;","Historical prepared manual-window evidence does not validate the replacement detector’s selected advance count;");
        }
    } else {
        plan = plan
            .split_inclusive('\n')
            .filter(|s| !s.starts_with("Autosave detector approximate bounds:"))
            .collect();
        plan=plan.replace("The blue control platform and detector chunk are within the modeled player view square; farther grid rows are outside.","The supplied control platform fixes the player column; verify loading beyond the player view square.");
        plan=plan.replace("The 900-game-tick grid cycle, calibration, survival feasibility, and predicted mob result have not been validated as a complete build.","The diagnostic captured-state fixture needed two natural autosaves to synchronize; survival feasibility and the predicted mob outcome remain unverified.");
        plan=plan.replace("The original loading grid, its calibration, and this mining setup have not been validated as a complete build.","Normal-terrain operation, automatic harvesting, extra-advance hardware and timing outside the prepared test windows remain unverified.");
        plan=plan.replace("Neither the autosave reset cycle, portal transfer, spawn, nor the design's rate has been reproduced in vanilla gameplay.","Diagnostic reset windows do not establish portal transfer, village recognition, target spawns or the rate of this generated placement.");
        if matches!(layout.mode, Mode::Mob { .. }) {
            plan=plan.replace("The supplied control platform fixes the player column; verify loading beyond the player view square.","The original Mob AFK column is preserved; the separate start platform does not set the search position.");
            plan=plan.replace("The diagnostic captured-state fixture needed two natural autosaves to synchronize;","Allow three natural autosaves after returning to AFK;");
        }
        if matches!(layout.mode, Mode::Fortune) {
            plan.push_str("\nFORTUNE TIMING: no automatic ore break or additional-advance mechanism is supplied. A manual break can complete in another tick phase, even after grid synchronization. The predicted quantity remains conditional; verify actual drops.\n");
        }
    }
    plan
}

// Match the legacy plan's six significant digits for summon coordinates.
fn coordinate(n: f64) -> String {
    if n.abs() >= 1e6 {
        let exp = n.abs().log10().floor() as i32;
        return format!("{}e+{exp:02}", coordinate(n / 10f64.powi(exp)));
    }
    let precision = if n == 0.0 {
        0
    } else {
        (5 - n.abs().log10().floor() as i32).max(0) as usize
    };
    let s = format!("{n:.precision$}");
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        s
    }
}

pub(super) fn combined(
    layout: &Layout,
    a: &Assembly,
    roof: Option<&Roof>,
    plan: &str,
    shift: i32,
) -> Result<String> {
    let Layout {
        player: (x, y, z),
        grid: (gx, gy, gz),
        mode,
        ..
    } = *layout;
    let (x, y, z) = (x, y + shift, z);
    let (gx, gy, gz) = (gx, gy + shift, gz);
    let low = (a.low.0, a.low.1 + shift, a.low.2);
    let (w, h, d) = a.size;
    let mut label = String::new();

    write!(
        label,
        "Combined schematic minimum corner: {}, {}, {}\nCombined dimensions: {} x {} x {}\n",
        low.0, low.1, low.2, w, h, d
    )?;
    match mode {
        Mode::Gold {
            scheduled: true, ..
        } => {
            write!(label,"The blue 3x3 platform and Player Spot sign mark where to stand. Switch the AFK lever ON and leave it on. Its edge pulse starts the grid, its separate enable line runs the autosave detector, and the detector repeats the shared two-line input automatically. Allow the first natural autosave to synchronize. No separate button is needed. Green concrete marks modeled mob spawn floors. Glass occupies each modeled spawn block; remove it to permit spawning and clear the headroom.\nDetector-driven repeated cycles passed two prepared vanilla 1.12.2 Survival-mode trials at server view distance 10; see docs/VALIDATION.md. Entirely survival-built construction and modded-server compatibility remain unverified. The desktop finder scans generated terrain blocks and structure bounds; population decoration and generation history remain unresolved. The schematic contains a large air volume: placing air can erase existing builds. Kill and collection mechanisms are not supplied. The portal array is sliced: bottom obsidian is absent and stepped packed-ice/water floors move pigmen south through open fence gates into a dry receiving channel outside the portal chunk. Import all portal blocks without neighbor updates; normal lighting requires a temporary complete frame and update-suppressed slicing. Pigmen spawn above the lower platform. The export does not supply an update suppressor.\n\n")?;
        }
        Mode::Gold {
            scheduled: false, ..
        } => {
            write!(label,"The blue 3x3 platform and Player Spot sign mark where to stand. Switch the single AFK lever ON and leave it on. Its edge primes the sand detector and pulses the original startup piston once. The separate detector output drives the preserved Xcom clock input; recurring pulses do not drive the startup piston. Allow a natural autosave for synchronization. Green concrete marks modeled mob spawn floors. Glass occupies each modeled spawn block; remove it to permit spawning and clear the headroom.\nPrepared vanilla1.12.2 view10 trials demonstrate repeated input cycles; mode-specific state alignment, transition failures and remaining conditional-roll limits depend on the active setup. A detector pulse does not establish the predicted RNG result. The desktop finder scans generated terrain blocks and structure bounds; population decoration and generation history remain unresolved. The schematic contains a large air volume: placing air can erase existing builds. Kill and collection mechanisms are not supplied. The portal array uses valid 16x16 apertures in each Z slice; see its plan instructions for lighting sequence and conditional RNG assumptions.\n\nRETROFIT ORIGINAL XCOM GRID ONLY: a non-air paste will not erase the obsolete detector. Before placing the new connected build in a world copy, clear its old detector box X={}..{}, Y={}..{}, Z={}..{}, except the clock input at ({},{},{}). Also clear the old feed at Y={}, X={}..{}, Z={}; at X={}, Y={}, Z={}..{}; and at X={}, Y={}, Z={}..{}. Clear before the new paste, because replacement routes reuse part of this space. No world is edited by export.\n\n",gx + 194,gx + 206,gy + 3,gy + 7,gz + 12,gz + 17,gx + 200,gy + 3,gz + 12,gy + 6,gx + 194,gx + 200,gz + 4,gx + 200,gy + 6,gz + 5,gz + 11,gx + 200,gy + 5,gz + 7,gz + 11)?;
        }
        _ => {
            if roof.is_some() {
                write!(label,"The original Mob AFK position is {}, {}, {}, on the added white support. First use the separate original grid control platform at {}, {}, {}. Switch the supplied lever at {}, {}, {} ON once and leave it ON. The complete Slowik hopper grid includes its embedded autosave circuitry and original startup line; no second detector or adapter is added. Preserve container contents, piston extensions, comparator output tags and captured power states. Import the captured circuit without neighbour updates and validate a world copy. Then return to the Mob AFK position and allow three natural autosaves to synchronize. The start lever is not at AFK; access/travel between these positions is not supplied.\nCheck reset timing separately at each view distance. Actual target timing, terrain history, other view distances, survival construction and rates remain conditional. The desktop scans generated terrain and structure bounds; population decoration and generation history remain unresolved. Placing schematic air can erase existing builds. Test a disposable world copy; a non-air paste does not remove an old grid or its detector. Kill and collection mechanisms are not supplied. Green concrete marks modeled mob spawn floors. Mob body volumes are air; clear the listed species-specific headroom before a non-air paste.\n\n",f64::from(x) + 0.5,y,f64::from(z) + 0.5,f64::from(gx) + 873.5,gy + 7,f64::from(gz) + 279.5,gx + 872,gy + 8,gz + 279)?;
            } else {
                write!(label,"Stand on the supplied white control platform at {}, {}, {}. Switch the supplied lever at {}, {}, {} ON once and leave it ON. The complete Slowik hopper grid includes its embedded autosave circuitry and original startup line; no second detector or adapter is added. Preserve container contents, piston extensions, comparator output tags and captured power states. Import the captured circuit without neighbour updates and validate a world copy. Allow two natural autosaves to synchronize.\nCheck reset timing separately at each view distance. Actual target timing, terrain history, other view distances, survival construction and rates remain conditional. The desktop scans generated terrain and structure bounds; population decoration and generation history remain unresolved. Placing schematic air can erase existing builds. Test a disposable world copy; a non-air paste does not remove an old grid or its detector. Kill and collection mechanisms are not supplied. Green concrete marks modeled mob spawn floors. Glass occupies each modeled spawn block; remove it to permit spawning and clear the headroom.\n\n",f64::from(x) + 0.5,y,f64::from(z) + 0.5,gx + 872,gy + 8,gz + 279)?;
            }
            write!(label,"Original grid portal strip: X={}, Y={}, Z={}..{}. Verify all three portal blocks remain after import; preserve the sliced shape and captured circuit states.\n\n",gx + 876,gy + 7,gz + 278,gz + 280)?;
        }
    }
    if matches!(mode, Mode::Iron { .. }) {
        write!(label,"The Iron component includes 300 adults in separate cells and 24 wooden doors; see the plan for the count threshold and village conditions.\n\n")?;
    }
    if !a.entities.is_empty() {
        writeln!(label,"The schematic contains 300 adult villagers in separate glass cells. Some importers discard entities; WorldEdit 6.1 cannot load them from legacy schematics. If they are missing, use these commands once each or bring villagers manually:")?;
        for entity in &a.entities {
            let Some(Value::List(List::Double(p))) = entity.get("Pos") else {
                return Err("Invalid villager".into());
            };
            writeln!(
                label,
                "/summon minecraft:villager {} {} {} {{Age:0}}",
                coordinate(p[0] + f64::from(low.0)),
                coordinate(p[1] + f64::from(low.1)),
                coordinate(p[2] + f64::from(low.2))
            )?;
        }
        label.push('\n');
    }
    if let Some(&Roof {
        min_x,
        max_x,
        min_z,
        max_z,
        control,
        spawn_y,
        radius,
        headroom,
        ..
    }) = roof
    {
        let roof_min = (min_x, min_z);
        let roof_max = (max_x, max_z);
        let roof_y = spawn_y + 3;
        let bound = control.1 + 2;

        write!(label,"Mob roof bounds: {}, {}, {} to {}, {}, {}. Opaque bottom stone slabs, half=bottom; no roof-top spawning.\nMob clearance: {} blocks high, {} x {} horizontal cells at each reported spawn block. Clear these volumes and any old glass guards before a non-air paste.\nSampled column highest opaque block: {}; heightmap={}; rounded Y bound={}. Roof opacity is included below this control. Verify daytime light after placement.\n\n",roof_min.0,roof_y,roof_min.1,roof_max.0,roof_y,roof_max.1,headroom,radius * 2 + 1,radius * 2 + 1,control.1,control.1 + 1,bound)?;
        write!(label,"Roof interior clearance: X={}..{}, Y={}..{}, Z={}..{}, except the listed green floors. Keep all other cells air; spawn-proof any existing terrain below the roof shadow. No terrain is removed by export.\n\n",roof_min.0,roof_max.0,spawn_y - 1,roof_y - 1,roof_min.1,roof_max.1)?;
        write!(label,"Height control block (stone): {}, {}, {}. Glass above it prevents spawning without changing the heightmap; keep the rest of the column clear and verify the heightmap after construction.\n\n",control.0,control.1,control.2)?;
    }
    let plan = plan
        .replace(
            "bullet-hopper-grid.schematic",
            "included in combined schematic",
        )
        .replace(
            "xcom-original-grid.schematic",
            "included in combined schematic",
        )
        .replace("tile-tick-grid.schematic", "included in combined schematic")
        .replace(
            "autosave-detector.schematic",
            "included in combined schematic",
        )
        .replace("golem-village.schematic", "included in combined schematic")
        .replace(
            "portal-platform.schematic",
            "included in combined schematic",
        )
        .replace(
            "Grid schematic:",
            "Grid component within combined schematic:",
        )
        .replace(
            "Village schematic:",
            "Village component within combined schematic:",
        )
        .replace(
            "Portal-platform schematic:",
            "Portal component within combined schematic:",
        )
        .replace(
            "Portal-array schematic:",
            "Portal component within combined schematic:",
        )
        .replace(
            "Autosave detector schematic:",
            "Autosave detector component within combined schematic:",
        );
    label.push_str(&plan);
    Ok(label)
}

// The CLI plan is a text artifact. Decode only records with world coordinates
// at this boundary so local offsets, RNG inputs, and explanatory text stay intact.
struct WorldPosition {
    x: f64,
    y: i32,
    z: f64,
}

impl WorldPosition {
    fn parse(value: &str) -> Option<(Self, &str)> {
        let (x, rest) = take_horizontal(value)?;
        let (y, rest) = take_integer(rest.strip_prefix(',')?.trim_start());
        let (z, rest) = take_horizontal(rest.strip_prefix(',')?.trim_start())?;
        Some((
            Self {
                x,
                y: y.parse().ok()?,
                z,
            },
            rest,
        ))
    }

    fn render(&self, out: &mut String, shift: i32) {
        let y = i64::from(self.y) + i64::from(shift);
        write!(out, "{}, {y}, {}", self.x, self.z).unwrap();
    }
}

fn take_integer(value: &str) -> (&str, &str) {
    let digits = value.strip_prefix('-').unwrap_or(value);
    let len = digits.bytes().take_while(u8::is_ascii_digit).count();
    value.split_at(value.len() - digits.len() + len)
}

// Horizontal positions are block coordinates or half-block centers, both
// representable exactly throughout the Minecraft coordinate range.
fn take_horizontal(value: &str) -> Option<(f64, &str)> {
    let (whole, rest) = take_integer(value);
    let (coordinate, rest) = if rest.starts_with(".5") {
        value.split_at(whole.len() + 2)
    } else {
        (whole, rest)
    };
    Some((coordinate.parse().ok()?, rest))
}

enum WorldHeight {
    Block(i32),
    Range(i32, i32),
    Pair(i32, i32),
}

impl WorldHeight {
    fn parse(value: &str) -> Option<(Self, &str)> {
        let (start, end) = take_integer(value);
        let start = start.parse().ok()?;
        for separator in ["..", ","] {
            if let Some(value) = end.strip_prefix(separator) {
                let (stop, rest) = take_integer(value);
                if let Ok(stop) = stop.parse() {
                    let height = if separator == ".." {
                        Self::Range(start, stop)
                    } else {
                        Self::Pair(start, stop)
                    };
                    return Some((height, rest));
                }
            }
        }
        Some((Self::Block(start), end))
    }

    fn render(&self, out: &mut String, shift: i32) {
        let shifted = |height| i64::from(height) + i64::from(shift);
        match *self {
            Self::Block(y) => write!(out, "{}", shifted(y)),
            Self::Range(low, high) => write!(out, "{}..{}", shifted(low), shifted(high)),
            Self::Pair(bottom, top) => write!(out, "{},{}", shifted(bottom), shifted(top)),
        }
        .unwrap();
    }
}

fn render_position_line(
    out: &mut String,
    label: &str,
    value: &str,
    bounds: bool,
    shift: i32,
) -> Option<()> {
    let coordinates = value.trim_start();
    let (start, rest) = WorldPosition::parse(coordinates)?;
    let (end, rest) = if bounds {
        let (end, rest) = WorldPosition::parse(rest.strip_prefix(" to ")?)?;
        (Some(end), rest)
    } else {
        (None, rest)
    };

    out.push_str(label);
    out.push(':');
    out.push_str(&value[..value.len() - coordinates.len()]);
    start.render(out, shift);
    if let Some(end) = end {
        out.push_str(" to ");
        end.render(out, shift);
    }
    out.push_str(rest);
    Some(())
}

fn render_height_line(out: &mut String, mut line: &str, shift: i32) {
    while let Some((before, value)) = line.split_once("y=") {
        out.push_str(before);
        out.push_str("y=");
        line = value;
        if let Some((height, rest)) = WorldHeight::parse(value) {
            height.render(out, shift);
            line = rest;
        }
    }
    out.push_str(line);
}

pub(super) fn shifted(plan: &str, shift: i32) -> String {
    let mut result =
        format!("Vertical placement shift: +{shift} blocks from the modeled baseline.\n\n");
    for line in plan.split_inclusive('\n') {
        let Some((label, value)) = line.split_once(':') else {
            result.push_str(line);
            continue;
        };
        let rendered = match label {
            "Suggested mining/player position"
            | "Suggested player position"
            | "Player position"
            | "Suggested village center"
            | "Modeled first golem spawn block"
            | "Placement minimum corner"
            | "Placement minimum corner (local 0,0,0)"
            | "Village schematic minimum corner"
            | "Tile-grid input block"
            | "Tile-grid input repeater"
            | "Start lever" => render_position_line(&mut result, label, value, false, shift),
            "Autosave detector approximate bounds"
            | "Embedded central circuitry bounds"
            | "Embedded central circuitry bounds (not a deletion mask)" => {
                render_position_line(&mut result, label, value, true, shift)
            }
            "Platform" if value.starts_with(" y=64; portal blocks: y=80..95") => {
                render_height_line(&mut result, line, shift);
                Some(())
            }
            "Water transport" | "Portal array" => {
                render_height_line(&mut result, line, shift);
                Some(())
            }
            _ => None,
        };
        if rendered.is_none() {
            result.push_str(line);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::shifted;

    #[test]
    fn shifts_world_positions_and_bounds_only() {
        let plan = concat!(
            "Suggested mining/player position: -0.5, -4, -210.5 (check terrain)\n",
            "Placement minimum corner (local 0,0,0): -5, 64, 19\n",
            "Embedded central circuitry bounds (not a deletion mask): -5, 64, 19 to 8, 78, 27. No separate detector.\n",
            "Autosave detector approximate bounds: 50, 67, -29 to 60, 71, -12\n",
            "Modeled first spawn offset from village center: -4, 3, 2\n",
            "World seed: -5\n",
            "Grid dimensions: 880 x 15 x 560"
        );
        assert_eq!(
            shifted(plan, 32),
            concat!(
                "Vertical placement shift: +32 blocks from the modeled baseline.\n\n",
                "Suggested mining/player position: -0.5, 28, -210.5 (check terrain)\n",
                "Placement minimum corner (local 0,0,0): -5, 96, 19\n",
                "Embedded central circuitry bounds (not a deletion mask): -5, 96, 19 to 8, 110, 27. No separate detector.\n",
                "Autosave detector approximate bounds: 50, 99, -29 to 60, 103, -12\n",
                "Modeled first spawn offset from village center: -4, 3, 2\n",
                "World seed: -5\n",
                "Grid dimensions: 880 x 15 x 560"
            )
        );
        assert!(shifted(plan, 64).contains("Suggested mining/player position: -0.5, 60, -210.5"));
    }

    #[test]
    fn shifts_exact_and_scheduled_portal_heights() {
        let plan = concat!(
            "Platform: y=64; portal blocks: y=80..95; obsidian frame y=79,96\n",
            "Platform: y=64; portal blocks: y=80..95; obsidian top frame y=96; bottom frame removed (sliced)\n",
            "Portal array: interior blocks x=-16..-1, y=80..95, z=0..15.\n",
            "Water transport: north floor y=64; middle floor y=63; south floor y=62; dry floor y=60. Clear the last row at y=64, x=-16..-1, z=16 before a non-air paste.\n",
            "Scheduled-reset tick model: playerCheckLight nextInt(1), three nextInt(11)\n"
        );
        assert_eq!(
            shifted(plan, 128),
            concat!(
                "Vertical placement shift: +128 blocks from the modeled baseline.\n\n",
                "Platform: y=192; portal blocks: y=208..223; obsidian frame y=207,224\n",
                "Platform: y=192; portal blocks: y=208..223; obsidian top frame y=224; bottom frame removed (sliced)\n",
                "Portal array: interior blocks x=-16..-1, y=208..223, z=0..15.\n",
                "Water transport: north floor y=192; middle floor y=191; south floor y=190; dry floor y=188. Clear the last row at y=192, x=-16..-1, z=16 before a non-air paste.\n",
                "Scheduled-reset tick model: playerCheckLight nextInt(1), three nextInt(11)\n"
            )
        );
    }
}
