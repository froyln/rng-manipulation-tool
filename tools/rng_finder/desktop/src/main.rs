#[cfg(feature = "registered-witch")]
mod registered;
mod registered_terrain;
mod preflight;
mod quad;
mod focus;
mod worker;
mod workbench;
use iced::{
    animation::Animation,
    widget::{
        self, button, checkbox, column, container, mouse_area, pick_list, row, scrollable, text,
        text_input, Space,
    },
    Color, Element, Fill, Subscription, Task, Theme,
};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use worker::{Coordinate, Event, MobRow, Worker};

const MODES: [&str; 6] = ["Mob", "Fortune", "Iron", "Gold", "Quad Witch", "Advanced Witch RNG"];
const ADVANCED_WITCH: usize = 5;
const QUAD_WITCH: usize = 4;
const BG: Color = Color::from_rgb8(30, 31, 34);
const SURFACE: Color = Color::from_rgb8(43, 45, 49);
const RAISED: Color = Color::from_rgb8(49, 51, 56);
const SOFT: Color = Color::from_rgb8(64, 66, 73);
const LINE: Color = Color::from_rgb8(120, 124, 134);
const INK: Color = Color::from_rgb8(242, 243, 245);
const MUTED: Color = Color::from_rgb8(181, 186, 193);
const ACCENT: Color = Color::from_rgb8(232, 174, 198);
const FOCUS: Color = ACCENT;
const SELECTED: Color = Color::from_rgb8(67, 46, 57);
const ACTION: Color = Color::from_rgb8(191, 129, 159);
const ACTION_HOVER: Color = Color::from_rgb8(210, 152, 180);
const ON_ACTION: Color = Color::from_rgb8(33, 21, 27);
const CAUTION: Color = Color::from_rgb8(240, 178, 50);
const CAUTION_BG: Color = Color::from_rgb8(53, 43, 32);
fn panel(_: &Theme) -> container::Style {
    container::Style {
        background: Some(SURFACE.into()),
        border: iced::Border { color: SOFT, width: 1.0, radius: 12.0.into() },
        ..Default::default()
    }
}
fn coordinate_preview(coordinates: &[Coordinate]) -> String {
    let points: Vec<_> = coordinates.iter().filter_map(|point| {
        let x = point.xyz[0].parse::<f64>().ok()?;
        let z = point.xyz[2].parse::<f64>().ok()?;
        (x.is_finite() && z.is_finite()).then_some((x,z,point.label.as_str()))
    }).collect();
    if points.len() < 2 { return "Coordinate preview needs two known positions.".into(); }
    let min_x = points.iter().map(|p|p.0).fold(f64::INFINITY,f64::min);
    let max_x = points.iter().map(|p|p.0).fold(f64::NEG_INFINITY,f64::max);
    let min_z = points.iter().map(|p|p.1).fold(f64::INFINITY,f64::min);
    let max_z = points.iter().map(|p|p.1).fold(f64::NEG_INFINITY,f64::max);
    let mut cells = [['.';31];11];
    let mut legend = Vec::new();
    for (index,(x,z,label)) in points.iter().take(26).enumerate() {
        let column = (((x-min_x)/(max_x-min_x).max(1.0))*30.0).round() as usize;
        let row = (((z-min_z)/(max_z-min_z).max(1.0))*10.0).round() as usize;
        let marker = (b'A'+index as u8) as char;
        cells[row][column] = if cells[row][column] == '.' {marker} else {'*'};
        legend.push(format!("{marker} {label}"));
    }
    format!("X {min_x:.1}..{max_x:.1} (left to right)\nZ {min_z:.1}..{max_z:.1} (top to bottom)\n{}\n{}\n* overlapping markers; positions only, not block geometry",
        cells.iter().map(|row|row.iter().collect::<String>()).collect::<Vec<_>>().join("\n"),legend.join(" · "))
}
fn blend(a: Color, b: Color, t: f32) -> Color {
    Color::from_rgba(
        a.r + (b.r - a.r) * t,
        a.g + (b.g - a.g) * t,
        a.b + (b.b - a.b) * t,
        a.a + (b.a - a.a) * t,
    )
}
fn anim(value: f32, ms: u64) -> Animation<f32> {
    Animation::new(value)
        .easing(iced::animation::Easing::EaseOutCubic)
        .duration(Duration::from_millis(ms))
}
fn sample(a: &Animation<f32>) -> f32 {
    a.interpolate_with(|v| v, Instant::now())
}

#[derive(Debug, Clone)]
enum Message {
    Workflow(usize),
    Mode(usize),
    Input(&'static str, String),
    Advanced,
    Trace(bool),
    ArithmeticBrowse,
    ArithmeticFile(Option<PathBuf>),
    Reduced(bool),
    Plan,
    Search(bool),
    SelectMob(String),
    MobPage(i32),
    MobFailures,
    Cancel,
    Tick,
    Hover(usize, bool),
    Copy(String),
    Browse(bool),
    Folder(bool, Option<PathBuf>),
    Keyboard(iced::keyboard::Event),
    Scale(f64),
}
struct Candidate {
    expected_sha256: Option<worker::ArtifactHashes>,
    plan: String,
    coordinates: Vec<Coordinate>,
    requirements: Vec<String>,
    region: Vec<String>,
    index: usize,
    directory: PathBuf,
}
struct MobBatch {
    id: String,
    fingerprint: String,
    values: Value,
    rows: BTreeMap<String, MobRow>,
    order: Vec<String>,
    selected: Option<String>,
    page: usize,
    complete: bool,
    counts: Option<workbench::BatchCounts>,
    enumeration_fraction: f32,
    checks_fraction: f32,
    selection_locked: bool,
    show_failures: bool,
}
impl MobBatch {
    fn matches(&self, batch: &str, fingerprint: &str) -> bool {
        self.id == batch && self.fingerprint == fingerprint
    }
    fn visible_ids(&self) -> Vec<&String> {
        self.order.iter().filter(|id| {
            let status=self.rows[*id].status.as_str();
            if self.show_failures {matches!(status,"rejected"|"error")} else {status=="accepted"}
        }).collect()
    }
    fn best(&self) -> Option<&String> {
        self.order.iter().find(|id|self.rows[*id].status=="accepted")
    }
    fn insert(&mut self, candidate: MobRow) -> bool {
        let previous=self.selected.clone();
        let id=candidate.id.clone();
        let preparing_selection=self.selected.as_ref()==Some(&id) && candidate.status=="checking"
            && self.rows.get(&id).is_some_and(|row|row.status=="accepted");
        self.order.retain(|other|other!=&id);
        let pos=self.order.binary_search_by(|other|self.rows[other].key().cmp(&candidate.key())).unwrap_or_else(|i|i);
        self.order.insert(pos,id.clone());
        self.rows.insert(id,candidate);
        if !self.selection_locked && !preparing_selection {self.selected=self.best().cloned();}
        previous!=self.selected
    }

}
struct Draft {
    arithmetic_stamp: Option<(u64, SystemTime)>,
    values: BTreeMap<String, String>,
    trace: bool,
    advanced: bool,
    plan_open: bool,
    result: Option<Candidate>,
    dirty: bool,
    batch: Option<MobBatch>,
}
impl Draft {
    fn pending_selection(&self) -> Option<String> {
        if self.dirty || self.result.is_some() {return None;}
        let batch=self.batch.as_ref().filter(|b|b.complete)?;
        batch.selected.as_ref().filter(|id|batch.rows[*id].status=="accepted").cloned()
    }
    fn can_export(&self) -> bool {
        self.result.is_some() && !self.dirty && self.batch.as_ref().is_none_or(|b|
            b.selected.as_ref().and_then(|id| b.rows.get(id)).is_some_and(|row| row.status=="accepted"))
    }
    fn new(mode: usize) -> Self {
        let mut values = BTreeMap::new();
        for (k, v) in [
            ("radius", if mode == 2 { "128" } else { "25" }),
            ("mob", "witch"),
            ("bound", "64"),
            ("max_clearance", "1000"),
            ("players_min", "1"),
            ("players_max", "1"),
            ("ore", "diamond"),
            ("level", "3"),
            ("target", "4"),
            ("advances", "0"),
            ("difficulty", "3"),
            ("successes", "1/3"),
            ("world", ""),
        ] {
            values.insert(k.into(), v.into());
        }
        if mode >= QUAD_WITCH {
            for (key,value) in [("quad_kind","Input schedules"),("quad_seed","3"),("quad_afk","2328,80,3528"),("quad_hut1",""),("quad_hut2",""),("quad_hut3",""),("quad_hut4",""),("quad_provenance",""),("quad_history","Infer from max players"),("quad_players","1"),("quad_order",""),("quad_order_provenance",""),("quad_reset","Bounded nextInt(60) x4"),("quad_search","Known region"),("quad_center","0,0"),("quad_radius","0"),("quad_low","0"),("quad_high","0"),("quad_heights","16,17")] { values.insert(key.into(),value.into()); }
            values.insert("arithmetic_request".into(), worker::arithmetic_request().display().to_string());
        }
        if mode == ADVANCED_WITCH {
            values.insert("quad_kind".into(),"Advanced comparison".into());
            let example: BTreeMap<String,String> = serde_json::from_str(include_str!("../../examples/advanced-witch-general-positive-form.json"))
                .expect("bundled Advanced Witch form is valid JSON");
            values.extend(example);
            values.insert("advanced_local_difficulty".into(),"".into());
            values.insert("advanced_halloween".into(),"false".into());
            values.insert("advanced_slime_seed".into(),"".into());
            values.insert("arithmetic_request".into(),worker::tool_dir().join("examples/advanced-witch.json").display().to_string());
        }
        #[cfg(feature = "registered-witch")]
        if mode >= QUAD_WITCH {
            if let Some(path) = registered::request_path(mode == ADVANCED_WITCH) {
                values.insert("arithmetic_request".into(), path.display().to_string());
            }
        }
        Self {
            arithmetic_stamp: None,
            values,
            trace: false,
            advanced: false,
            plan_open: false,
            result: None,
            dirty: false,
            batch: None,
        }
    }
}
struct App {
    workflow: usize,
    shared: BTreeMap<String, String>,
    drafts: [Draft; 6],
    mode: usize,
    worker: Option<Worker>,
    stage: String,
    error: Option<String>,
    error_field: Option<String>,
    diagnostics: String,
    pending: PathBuf,
    session: PathBuf,
    registered_terrain: Option<registered_terrain::Session>,
    serial: usize,
    terminal: bool,
    active_batch: bool,
    active_export: bool,
    active_prepare: bool,
    started: Instant,
    cancelling: Option<Instant>,
    dialog: bool,
    reduced: bool,
    scale: f64,
    hover: [Animation<f32>; 14],
    tabs: [Animation<f32>; 6],
    reveal: Animation<f32>,
}
impl Drop for App {
    fn drop(&mut self) {
        self.worker.take();
        let _ = std::fs::remove_dir_all(&self.session);
    }
}
impl App {
    fn arithmetic(&self) -> bool { self.mode >= QUAD_WITCH }
    fn arithmetic_stamp(&self) -> Option<(u64,SystemTime)> {
        let metadata=std::fs::metadata(&self.drafts[self.mode].values["arithmetic_request"]).ok()?;
        Some((metadata.len(),metadata.modified().ok()?))
    }
    #[cfg(test)]
    fn new() -> Self {
        Self::with_terrain(None)
    }
    fn with_terrain(registered_terrain: Option<registered_terrain::Session>) -> Self {
        let temporary = registered_terrain.as_ref().map_or_else(
            std::env::temp_dir,
            |session| session.temporary.clone(),
        );
        let session = temporary.join(format!(
            "rng-desktop-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut directory = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            directory.mode(0o700);
        }
        directory.create(&session).expect("Could not create desktop temporary directory");
        Self {
            workflow: 0,
            shared: [("seed", ""), ("view", "10"), ("x", "0"), ("z", "0")]
                .map(|(k, v)| (k.into(), v.into()))
                .into(),
            drafts: std::array::from_fn(Draft::new),
            mode: 0,
            worker: None,
            stage: "Enter a world creation seed to begin.".into(),
            error: None,
            error_field: None,
            diagnostics: String::new(),
            pending: PathBuf::new(),
            session,
            registered_terrain,
            serial: 0,
            terminal: false,
            active_batch: false,
            active_export: false,
            active_prepare: false,
            started: Instant::now(),
            cancelling: None,
            dialog: false,
            reduced: std::env::var_os("RNG_REDUCED_MOTION").is_some(),
            scale: 1.0,
            hover: std::array::from_fn(|_| anim(0.0, 120)),
            tabs: std::array::from_fn(|i| anim(if i == 0 { 1.0 } else { 0.0 }, 160)),
            reveal: anim(0.0, 180),
        }
    }
    fn busy(&self) -> bool {
        self.worker.is_some() || self.dialog
    }
    fn tween(&self, target: f32, ms: u64) -> Animation<f32> {
        anim(target, if self.reduced { 0 } else { ms })
    }
    fn start(&mut self, request: Value) {
        if request["action"] != "export" && request["action"] != "world" {
            self.workflow = 1;
        }
        self.error = None;
        self.error_field = None;
        self.diagnostics.clear();
        self.terminal = false;
        self.active_batch = request["action"] == "mob_batch";
        self.active_export = request["action"] == "export";
        self.active_prepare = request["action"] == "mob_prepare";
        self.started = Instant::now();
        self.cancelling = None;
        #[cfg(feature = "registered-witch")]
        if registered::active() && self.arithmetic() && request["action"] != "world" {
            let draft = if self.active_export { self.request(false) } else { request.clone() };
            let result = registered::command(draft["action"].as_str().unwrap_or_default())
                .and_then(|command| Worker::launch(&worker::tool_dir(), command, request));
            match result {
                Ok(worker) => self.worker = Some(worker),
                Err(e) => self.error = Some(e),
            }
            return;
        }
        let command = self.registered_terrain.as_ref().map_or(Ok(None), |session| {
            session.command(&request, !self.arithmetic())
        });
        let tool = worker::tool_dir();
        let result = match command {
            Ok(Some(command)) => Worker::launch(&tool, command, request),
            Ok(None) => Worker::start(&tool, request),
            Err(error) => Err(error),
        };
        match result {
            Ok(worker) => self.worker = Some(worker),
            Err(e) => self.error = Some(e),
        }
    }
    fn request(&self, next: bool) -> Value {
        let d = &self.drafts[self.mode];
        if self.mode == ADVANCED_WITCH {return json!({"action":"advanced_witch","request_path":d.values["arithmetic_request"],"values":d.values,"output":self.pending});}
        if self.arithmetic() {
            if d.values["quad_kind"] == "Input schedules" {return json!({"action":"quad_schedule","values":d.values,"output":self.pending});}
            if d.values["quad_kind"] == "Perimeter request" {return json!({"action":"quad_perimeter","request_path":d.values["arithmetic_request"],"output":self.pending});}
            if d.values["quad_kind"] == "Perimeter search" {return json!({"action":"quad_perimeter_search","request_path":d.values["arithmetic_request"],"values":d.values,"output":self.pending});}
            return json!({"action":"arithmetic","request_path":d.values["arithmetic_request"],"output":self.pending});
        }
        let mut v: serde_json::Map<String, Value> = self
            .shared
            .iter()
            .chain(d.values.iter())
            .map(|(k, v)| (k.clone(), json!(v)))
            .collect();
        v.insert("exact".into(), json!(d.trace));
        v.insert("skip".into(), json!("0"));
        if next {
            if let Some(c) = &d.result {
                v.insert("skip".into(), json!((c.index + 1).to_string()));
                if c.region.len() == 2 {
                    v.insert("exclude_region".into(), json!(c.region));
                }
            }
        }
        json!({"action":"search","mode":MODES[self.mode],"values":v,"output":self.pending})
    }
    fn accept_world(&mut self, path: String, seed: String) {
        self.drafts[self.mode].values.insert("world".into(), path);
        self.shared.insert("seed".into(), seed);
        for draft in &mut self.drafts { draft.dirty = true; }
        self.stage = "Seed loaded from saved world. No world is edited.".into();
        self.terminal = true;
    }
    fn update(&mut self, message: Message) -> Task<Message> {
        let mut focus_field = None;
        match message {
            Message::Workflow(step) if step < 3 => {
                self.workflow = step;
                if !self.arithmetic() {
                    return widget::operation::snap_to("workbench-section", scrollable::RelativeOffset::START);
                }
            }
            Message::Mode(i) if !self.busy() => {
                self.mode = i;
                self.workflow = 0;
                let now = Instant::now();
                for j in 0..MODES.len() {
                    let target = if i == j { 1.0 } else { 0.0 };
                    if self.reduced {
                        self.tabs[j] = anim(target, 0)
                    } else {
                        self.tabs[j].go_mut(target, now);
                    }
                }
                self.reveal = self.tween(if self.drafts[i].advanced { 1.0 } else { 0.0 }, 180);
                self.error = None;
                self.stage = if self.arithmetic() {
                    if self.mode == ADVANCED_WITCH {"Advanced Witch: choose a finite declared comparison request."} else {"Quad Witch: enter input schedules or choose advanced arithmetic."}
                } else if self.drafts[i].dirty {
                    "Settings changed. Find a new candidate to export."
                } else if self.drafts[i].result.is_some() {
                    "Modeled candidate ready. Review the build requirements."
                } else {
                    "Enter settings, then find a candidate."
                }
                .into();
                return widget::operation::focus(format!("tab-{i}"));
            }
            Message::Input(key, value) if !self.busy() => {
                if self.shared.contains_key(key) {
                    self.shared.insert(key.into(), value);
                    for d in &mut self.drafts {
                        d.dirty = true;
                    }
                } else {
                    self.drafts[self.mode].values.insert(key.into(), value);
                    self.drafts[self.mode].dirty = true;
                }
                self.stage = if self.arithmetic() {"Quad Witch inputs changed. Run again before export."} else {"Settings changed. Find a new candidate to export."}.into();
                self.error = None;
            }
            Message::ArithmeticBrowse if self.arithmetic() && !self.busy() => {
                self.dialog = true;
                return Task::perform(async {
                    rfd::AsyncFileDialog::new().set_title("Choose explicit arithmetic request JSON").add_filter("JSON", &["json"]).pick_file().await.map(|p|p.path().to_path_buf())
                }, Message::ArithmeticFile);
            }
            Message::ArithmeticFile(path) => {
                self.dialog = false;
                if let Some(path) = path { return self.update(Message::Input("arithmetic_request",path.display().to_string())); }
            }
            Message::Advanced => {
                let d = &mut self.drafts[self.mode];
                d.advanced = !d.advanced;
                let target = if d.advanced { 1.0 } else { 0.0 };
                if self.reduced {
                    self.reveal = anim(target, 0)
                } else {
                    self.reveal.go_mut(target, Instant::now());
                }
            }
            Message::Trace(value) if !self.busy() => {
                self.drafts[self.mode].trace = value;
                self.drafts[self.mode].dirty = true;
            }
            Message::Reduced(value) => {
                self.reduced = value;
                if value {
                    for a in &mut self.hover {
                        *a = anim(a.value(), 0)
                    }
                    for a in &mut self.tabs {
                        *a = anim(a.value(), 0)
                    }
                    self.reveal = anim(self.reveal.value(), 0);
                }
            }
            Message::Plan => self.drafts[self.mode].plan_open = !self.drafts[self.mode].plan_open,
            Message::Hover(i, value) => {
                let target = if value { 1.0 } else { 0.0 };
                if self.reduced {
                    self.hover[i] = anim(target, 0)
                } else {
                    self.hover[i].go_mut(target, Instant::now());
                }
            }
            Message::Search(next) if !self.busy() => {
                self.workflow = 0;
                if self.arithmetic() {
                    if self.drafts[self.mode].values["quad_kind"] == "Input schedules" {
                        if let Err((field,message))=quad::validate_size(&self.drafts[self.mode].values) {self.error_field=Some(field.into());self.error=Some(message);return widget::operation::focus(field);}
                    }
                    if self.drafts[self.mode].values["quad_kind"] == "Perimeter search" {
                        if let Err((field,message))=quad::validate_perimeter_file(&self.drafts[self.mode].values["arithmetic_request"],&self.drafts[self.mode].values) {self.error_field=Some(field.into());self.error=Some(message);return widget::operation::focus(field);}
                    }
                    self.drafts[self.mode].arithmetic_stamp = self.arithmetic_stamp();
                    self.serial += 1;
                    self.pending = self.session.join(format!("arithmetic-{}",self.serial));
                    self.drafts[self.mode].result = None;
                    self.drafts[self.mode].batch = None;
                    self.drafts[self.mode].dirty = true;
                    self.stage = format!("Preparing {} input calculation…",MODES[self.mode]);
                    let request = self.request(false);
                    self.start(request);
                    return Task::none();
                }
                if self.shared["seed"].trim().is_empty() {
                    self.error = Some("Enter a world creation seed.".into());
                    return widget::operation::focus("seed").chain(focus::reveal());
                }
                self.serial += 1;
                self.pending = self.session.join(format!("candidate-{}", self.serial));
                self.stage = "Calculating candidate…".into();
                let mut request=self.request(next);
                {
                    request["action"]=json!("mob_batch");
                    request["batch"]=json!(self.serial.to_string());
                    let d=&mut self.drafts[self.mode];
                    if let Some(previous)=d.result.take() {
                        if previous.directory.starts_with(&self.session) {let _=std::fs::remove_dir_all(previous.directory);}
                    }
                    if let Some(previous)=&d.batch {
                        let _=std::fs::remove_dir_all(self.session.join(format!("candidate-{}",previous.id)));
                    }
                    d.dirty=false;
                    d.advanced=false;
                    self.reveal=anim(0.0,0);
                    d.batch=Some(MobBatch {id:self.serial.to_string(),fingerprint:String::new(),values:request["values"].clone(),
                        rows:BTreeMap::new(),order:vec![],selected:None,page:0,complete:false,counts:None,enumeration_fraction:0.0,checks_fraction:0.0,selection_locked:false,show_failures:false});
                }
                self.start(request);
            }
            Message::SelectMob(id) if !self.drafts[self.mode].dirty && (!self.busy() || self.active_batch) => {
                let d=&mut self.drafts[self.mode];
                if let Some(batch)=&mut d.batch {
                    if batch.rows.contains_key(&id) {
                        if batch.selected.as_ref()==Some(&id) && d.result.is_some() {return Task::none();}
                        batch.selected=Some(id.clone());
                        batch.selection_locked=true;
                        focus_field=Some(format!("mob-{id}"));
                        if let Some(index)=batch.visible_ids().iter().position(|other|*other==&id) {batch.page=index/30;}
                        if let Some(previous)=d.result.take() {
                            // The running batch owns its own replacement/cleanup boundary.
                            if self.worker.is_none() && previous.directory.starts_with(&self.session) {
                                let _=std::fs::remove_dir_all(previous.directory);
                            }
                        }
                        if let Some(worker)=&mut self.worker {
                            if let Err(error)=worker.send(&json!({"batch":batch.id,"fingerprint":batch.fingerprint,"id":id})) {self.error=Some(error);}
                        } else if batch.rows[&id].status=="accepted" {
                            self.serial+=1;
                            self.pending=self.session.join(format!("selection-{}",self.serial));
                            let request=json!({"action":"mob_prepare","batch":batch.id,"fingerprint":batch.fingerprint,
                                "mode":MODES[self.mode],"values":batch.values,"id":id,"output":self.pending});
                            self.stage="Preparing selected candidate; rechecking base terrain…".into();
                            let workbench_section = self.workflow;
                            self.start(request);
                            self.workflow = workbench_section;
                        }
                    }
                }
            }
            Message::MobFailures => {
                if let Some(batch)=&mut self.drafts[self.mode].batch {batch.show_failures=!batch.show_failures;batch.page=0;}
            }
            Message::MobPage(delta) => {
                if let Some(batch)=&mut self.drafts[self.mode].batch {
                    batch.page=(batch.page as i32+delta).max(0) as usize;
                    batch.page=batch.page.min(batch.visible_ids().len().saturating_sub(1)/30);
                }
            }
            Message::Cancel => {
                if let Some(w) = &mut self.worker {
                    if self.cancelling.is_none() && !self.terminal {
                        w.cancel();
                        self.cancelling = Some(Instant::now());
                        self.stage = "Cancelling…".into();
                    }
                }
            }
            Message::Tick => {
                if self.arithmetic() && self.drafts[self.mode].values["quad_kind"] != "Input schedules" && self.worker.is_none() && self.drafts[self.mode].result.is_some()
                    && self.drafts[self.mode].arithmetic_stamp != self.arithmetic_stamp() {
                    self.drafts[self.mode].dirty = true;
                }
                let mut events = Vec::new();
                let mut disconnected = false;
                if let Some(w) = &mut self.worker {
                    for _ in 0..256 {
                        match w.events.try_recv() {
                            Ok(e) => events.push(e),
                            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                                disconnected = true;
                                break;
                            }
                            Err(_) => break,
                        }
                    }
                }
                for event in events {
                    match event {
                        Err(details) => self.diagnostics = details,
                        // A committed export may race Cancel. Preserve its result or rollback error.
                        Ok(_) if self.cancelling.is_some() && !self.active_export => {}
                        Ok(Event::Progress { stage }) => self.stage = stage,
                        Ok(Event::Result {
                            expected_sha256,
                            plan,
                            coordinates,
                            region,
                            index,
                            requirements,
                        }) => {
                            self.drafts[self.mode].result = Some(Candidate {
                                expected_sha256,
                                plan,
                                coordinates,
                                region,
                                index,
                                requirements,
                                directory: self.pending.clone(),
                            });
                            self.drafts[self.mode].dirty = false;
                            self.stage = if self.arithmetic() {if self.mode == ADVANCED_WITCH {"Advanced Witch conditional comparison ready; review unavailable dependencies."} else {"Quad Witch inputs ready; witches are not predicted."}} else {"Modeled candidate ready. Review the build requirements."}.into();
                            self.terminal = true;
                        }
                        Ok(Event::Batchstarted {batch,fingerprint}) => {
                            if let Some(b)=&mut self.drafts[self.mode].batch {
                                if b.id==batch {b.fingerprint=fingerprint;}
                            }
                        }
                        Ok(Event::Mobcandidate {batch,fingerprint,candidate}) => {
                            let mut control=None;
                            if let Some(b)=&mut self.drafts[self.mode].batch {
                                if b.matches(&batch,&fingerprint) && b.insert(candidate) {
                                    control=Some(json!({"batch":b.id,"fingerprint":b.fingerprint,"id":b.selected}));
                                }
                            }
                            if let Some(control)=control {
                                self.drafts[self.mode].result=None;
                                if let Some(worker)=&mut self.worker {let _=worker.send(&control);}
                            }
                        }
                        Ok(Event::Batchprogress {batch,fingerprint,visited,total,found,accepted,rejected,errors,pending,complete}) => {
                            if let Some(b)=&mut self.drafts[self.mode].batch {
                                if b.matches(&batch,&fingerprint) {
                                    b.complete=complete;
                                    b.enumeration_fraction=if total==0 {1.0} else {visited as f32/total as f32};
                                    b.checks_fraction=if found==0 {if visited==total {1.0} else {0.0}} else {(accepted+rejected+errors) as f32/found as f32};
                                    b.counts=Some(workbench::BatchCounts {visited,total,found,accepted,rejected,errors,pending});
                                    self.stage=if complete {"Search complete. The recommended checked location is first in the results."} else {if visited<total {"Enumerating RNG matches in the selected region range…"} else {"Checking candidate geometry and terrain. Ordering is provisional."}}.into();
                                }
                            }
                        }
                        Ok(Event::Batchdone {batch,fingerprint}) => {
                            if self.drafts[self.mode].batch.as_ref().is_some_and(|b|b.matches(&batch,&fingerprint)) {self.terminal=true;}
                        }
                        Ok(Event::Mobartifact {expected_sha256,batch,fingerprint,id,directory,plan,mut coordinates,requirements}) => {
                            if let Some(b)=&self.drafts[self.mode].batch {
                                if b.matches(&batch,&fingerprint) && b.selected.as_deref()==Some(&id) && !self.drafts[self.mode].dirty {
                                    if self.mode==0 {coordinates.push(Coordinate {label:"First conditional target".into(),xyz:b.rows[&id].target.map(|n|n.to_string())});}
                                    self.drafts[self.mode].result=Some(Candidate {expected_sha256,plan,coordinates,requirements,region:vec![],index:0,directory:directory.into()});
                                }
                            }
                            if !self.active_batch {self.terminal=true;self.stage="Selected candidate ready. Base-generation checks passed.".into();}
                        }
                        Ok(Event::World { path, seed }) => {
                            self.accept_world(path, seed);
                        }
                        Ok(Event::Exported { paths }) => {
                            self.stage = format!("Saved files: {}", paths.join("  •  "));
                            self.terminal = true;
                        }
                        Ok(Event::Error { message, field }) => {
                            if field.is_some() { self.workflow = 0; }
                            if self.arithmetic() { self.drafts[self.mode].dirty = true; }
                            focus_field = field.clone();
                            self.error_field = field;
                            self.error = Some(message);
                            self.stage = if self.arithmetic() {"Witch calculation failed. Check the indicated inputs and run again."} else {"Action failed. Your settings and previous candidate are retained."}.into();
                            self.terminal = true;
                        }
                        Ok(Event::Cancelled) => {
                            if self.active_export {
                                self.stage = "Export cancelled.".into();
                            }
                            self.terminal = true;
                        }
                    }
                }
                let timed_out = self
                    .cancelling
                    .is_some_and(|t| t.elapsed() > Duration::from_secs(2));
                let finished = if let Some(w) = &mut self.worker {
                    disconnected && w.finished()
                } else {
                    false
                };
                if timed_out && !finished {
                    if let Some(worker) = &mut self.worker {
                        worker.force_stop();
                    }
                }
                if finished {
                    self.worker.take();
                    if self.active_batch {
                        if let Some(b)=&mut self.drafts[self.mode].batch {
                            if self.cancelling.is_some() || !self.terminal {
                                b.complete=false;
                                for row in b.rows.values_mut() {
                                    if row.status=="checking" {row.status="unchecked".into();row.reason="Check interrupted; range incomplete.".into();}
                                }
                            }
                        }
                    }
                    let was_cancelled=self.cancelling.take().is_some();
                    if was_cancelled && self.active_export {
                        if !self.terminal {
                            self.error = Some("Export interrupted. Check the destination for partial files.".into());
                            self.stage = "Export status unknown.".into();
                        }
                    } else if was_cancelled {
                        self.stage = if self.arithmetic() {"Witch calculation cancelled. No new result is available."} else {"Search cancelled. Discovered rows remain; the requested range is incomplete."}.into();
                    } else if !self.terminal {
                        self.error = Some(format!(
                            "Worker stopped before completing. {}",
                            self.diagnostics
                        ));
                    }
                    // A click can arrive after Python's final check but before its pipe closes.
                    if self.active_batch && !was_cancelled && self.error.is_none() {
                        if let Some(id)=self.drafts[self.mode].pending_selection() {
                            return self.update(Message::SelectMob(id));
                        }
                    }
                }
            }
            Message::Copy(value) => return iced::clipboard::write(value),
            Message::Browse(export) if !self.busy() => {
                if export
                    && !self.drafts[self.mode].can_export()
                {
                    return Task::none();
                }
                self.dialog = true;
                return Task::perform(
                    async move {
                        rfd::AsyncFileDialog::new()
                            .set_title(if export {
                                "Export result files"
                            } else {
                                "Select saved Overworld (read-only)"
                            })
                            .pick_folder()
                            .await
                            .map(|f| f.path().to_path_buf())
                    },
                    move |p| Message::Folder(export, p),
                );
            }
            Message::Folder(export, path) => {
                self.dialog = false;
                if let Some(path) = path {
                    if export {
                        let draft = &self.drafts[self.mode];
                        if !self.busy() && draft.can_export() {
                            let path = if let Some(session) = &self.registered_terrain {
                                match session.destination(&path) {
                                    Ok(path) => path,
                                    Err(error) => {
                                        self.error = Some(error);
                                        return Task::none();
                                    }
                                }
                            } else {
                                path
                            };
                            let c = draft.result.as_ref().unwrap();
                            let mut request =
                                json!({"action":"export","source":c.directory,"destination":path});
                            if !self.arithmetic() {
                                let Some(hashes) = &c.expected_sha256 else {
                                    self.error = Some("Candidate hashes missing. Find the candidate again.".into());
                                    return Task::none();
                                };
                                request["expected_sha256"] = json!(hashes);
                                if c.plan.contains("Finite populated inventory JSON:") {
                                    request["require_populated"] = json!(true);
                                }
                            }
                            self.stage = "Saving result files…".into();
                            self.start(request);
                        }
                    } else {
                        self.stage = "Checking saved world…".into();
                        self.start(json!({"action":"world","path":path}));
                    }
                }
            }
            Message::Scale(scale) => self.scale = scale,
            Message::Keyboard(iced::keyboard::Event::KeyPressed { key, modifiers, .. }) => {
                use iced::keyboard::{key::Named, Key};
                if key == Key::Named(Named::Escape) {
                    return self.update(Message::Cancel);
                }
                if key == Key::Named(Named::Tab) {
                    return if modifiers.shift() {
                        widget::operation::focus_previous().chain(focus::reveal())
                    } else {
                        widget::operation::focus_next().chain(focus::reveal())
                    };
                }
                if modifiers.control() && key == Key::Named(Named::Enter) {
                    return self.update(Message::Search(false));
                }
                if modifiers.control() && key.as_ref() == Key::Character("s") {
                    return self.update(Message::Browse(true));
                }
            }
            _ => {}
        }
        if let Some(field) = focus_field {
            return widget::operation::focus(field).chain(focus::reveal());
        }
        Task::none()
    }
    fn subscription(&self) -> Subscription<Message> {
        let active = self.worker.is_some()
            || self
                .hover
                .iter()
                .chain(self.tabs.iter())
                .chain([&self.reveal])
                .any(|a| a.is_animating(Instant::now()));
        let ticks = if active {
            iced::time::every(Duration::from_millis(16)).map(|_| Message::Tick)
        } else {
            Subscription::none()
        };
        Subscription::batch([ticks, iced::keyboard::listen().map(Message::Keyboard)])
    }
    fn field<'a>(&'a self, key: &'static str, label: &'a str) -> Element<'a, Message> {
        let value = self
            .shared
            .get(key)
            .unwrap_or_else(|| &self.drafts[self.mode].values[key]);
        let mut input = text_input("", value).id(key).padding(10).size(14);
        if !self.busy() {
            input = input.on_input(move |v| Message::Input(key, v));
        }
        let mut field = column![text(label).size(13), input].spacing(7);
        if self.error_field.as_deref() == Some(key) {
            if let Some(error) = &self.error {
                field = field.push(text(error).size(12).color(CAUTION));
            }
        }
        field.into()
    }
    fn choice<'a>(
        &'a self,
        key: &'static str,
        label: &'a str,
        options: &'static [&'static str],
    ) -> Element<'a, Message> {
        let value = self.drafts[self.mode].values[key].as_str();
        let picker = pick_list(options, Some(value), move |v| Message::Input(key, v.into()))
            .padding(10)
            .width(Fill);
        // Freeze choices while a request owns the input snapshot.
        let control: Element<_> = if self.busy() {
            text(value).into()
        } else {
            let index = options.iter().position(|v| *v == value).unwrap_or(0);
            let keys = vec![
                (
                    iced::keyboard::Key::Named(iced::keyboard::key::Named::ArrowRight),
                    Message::Input(key, options[(index + 1) % options.len()].into()),
                ),
                (
                    iced::keyboard::Key::Named(iced::keyboard::key::Named::ArrowLeft),
                    Message::Input(
                        key,
                        options[(index + options.len() - 1) % options.len()].into(),
                    ),
                ),
            ];
            focus::wrap(picker, key, keys)
        };
        column![text(label).size(13), control].spacing(7).into()
    }
    fn action<'a>(
        &'a self,
        id: usize,
        label: impl Into<String>,
        message: Message,
        enabled: bool,
        primary: bool,
    ) -> Element<'a, Message> {
        let t = sample(&self.hover[id]);
        let b = button(text(label.into()).size(14))
            .padding([11, 16])
            .on_press_maybe(enabled.then_some(message.clone()))
            .style(move |_, status| {
                let mut s = button::Style::default();
                let primary = primary && enabled;
                let base = if primary { ACTION } else { RAISED };
                let hover = if primary { ACTION_HOVER } else { SELECTED };
                s.background = Some(blend(base, hover, t).into());
                s.text_color = if primary { ON_ACTION } else if enabled { INK } else { MUTED };
                s.border = iced::Border {
                    color: if primary || status == button::Status::Hovered {
                        FOCUS
                    } else if enabled {
                        LINE
                    } else {
                        SOFT
                    },
                    width: 1.0,
                    radius: 7.0.into(),
                };
                if status == button::Status::Pressed {
                    s.background = Some(blend(base, BG, 0.25).into());
                }
                s
            });
        focus::wrap(
            mouse_area(b)
                .on_enter(Message::Hover(id, true))
                .on_exit(Message::Hover(id, false)),
            format!("action-{id}"),
            if enabled {
                focus::activate(message)
            } else {
                vec![]
            },
        )
    }
    fn quad_form(&self) -> Element<'_,Message> {
        let d=&self.drafts[self.mode];
        if d.values["quad_kind"]=="Perimeter search" {
            return column![self.field("arithmetic_request","Four-hut physical perimeter JSON file"),self.action(7,"Choose perimeter JSON…",Message::ArithmeticBrowse,!self.busy(),false),
                self.field("quad_seed","Numeric world/reset seed (signed64)"),
                self.choice("quad_search","Reset search scope", &["Known region","Region radius"]),
                self.field("quad_center","Known/center reset block X,Z (floor divided by1280)"),
                self.field("quad_radius","Region radius0..2 (Known region uses0)"),
                self.field("quad_low","First raw advance0..1000"),self.field("quad_high","Last raw advance0..1000 inclusive"),
                self.field("quad_heights","Platform feet heights, comma separated; at most64 total candidates")].spacing(12).into();
        }
        if d.values["quad_kind"]=="Perimeter request" {
            return column![self.field("arithmetic_request","Four-hut perimeter scene JSON file"),self.action(7,"Choose request JSON…",Message::ArithmeticBrowse,!self.busy(),false)].spacing(12).into();
        }
        if d.values["quad_kind"]=="Arithmetic request" {
            return column![self.field("arithmetic_request","Explicit arithmetic JSON file"),self.action(7,"Choose request JSON…",Message::ArithmeticBrowse,!self.busy(),false)].spacing(12).into();
        }
        let mut form=column![
            self.field("quad_seed","Numeric world seed (signed64)"),
            self.field("quad_afk","AFK X,Y,Z (block coordinates)"),
            text("Hut geometry").size(18).color(FOCUS),
            text("Each hut: chunkX,chunkZ;minX,minY,minZ,maxX,maxY,maxZ. Actual adjusted box; unused huts blank.").size(13),
            self.field("quad_hut1","Hut1"),self.field("quad_hut2","Hut2"),self.field("quad_hut3","Hut3"),self.field("quad_hut4","Hut4"),
            self.field("quad_provenance","Box/populated-height provenance (save/capture/source; not independently verified)"),
            text("Chunk history").size(18).color(FOCUS),
            self.choice("quad_history","Chunk-order history", &["Infer from max players","Captured exact order"]),
            self.field("quad_players","Maximum historical players1..100 (inference only)")
        ].spacing(12);
        if d.values["quad_history"]=="Captured exact order" {
            form=form.push(self.field("quad_order","Captured225-chunk order JSON [[x,z],…]")).push(self.field("quad_order_provenance","Order capture/history provenance"));
        }
        form.push(text("Reset & search range").size(18).color(FOCUS)).push(self.choice("quad_reset","Reset profile", &["Bounded nextInt(60) x4","Idealized four raw draws"]))
            .push(self.choice("quad_search","Search scope", &["Known region","Region radius"]))
            .push(self.field("quad_center","Known/center block X,Z (floor division by1280)"))
            .push(self.field("quad_radius","Region radius0..8 (Known region uses0)"))
            .push(self.field("quad_low","First raw advance0..1000"))
            .push(self.field("quad_high","Last raw advance0..1000 (inclusive; at most100000 pairs)")).into()
    }
    fn settings(&self) -> Element<'_, Message> {
        let d = &self.drafts[self.mode];
        if self.mode == ADVANCED_WITCH {
            return column![text("Advanced Witch RNG").size(26),
                text("Compare finite general-biome scenes, optional huts, reset regions and joint global-state ensembles. Supplied facts only; physical reset, dark portals and complete-cycle production remain unavailable.").size(13).color(CAUTION),
                text("Default: recorded no-hut laboratory comparison, platforms versus no platforms (4 versus 0 Witches). Its reset-equivalent seed and supplied RNG states are a demonstration, not natural-world discovery. Edited inputs need their own validation.").size(13).color(CAUTION),
                self.choice("advanced_input","Input source", &["Build laboratory inputs","Advanced JSON"]),
                self.choice("advanced_profile","Acquisition / assumptions", &["Controlled unticked laboratory","Natural acquisition unavailable"]),
                text("Geometry & player positions").size(18).color(FOCUS),
                self.field("advanced_chamber","Opaque chamber minX,minZ,maxX,maxZ,roofY"),
                self.field("advanced_layers","Feet heights per geometry, comma separated; semicolon alternatives; none removes platforms"),
                self.field("quad_afk","Player / AFK X,Y,Z"),
                self.field("advanced_spawn","World spawn X,Y,Z"),
                text("Chunk order & entity assumptions").size(18).color(FOCUS),
                self.choice("advanced_order","Chunk order profile", &["Declared ordered prefix","Fresh Java8 inferred prefix"]),
                self.field("advanced_chunks","Declared ordered chunk X,Z pairs, separated by semicolon"),
                self.field("advanced_prefix","Fresh inferred prefix length1..16; history unverified"),
                self.choice("advanced_biome","Biome monster list", &["Plains default515"]),
                self.field("advanced_huts","Optional synthetic hut: minX,minY,minZ,maxX,maxY,maxZ;facing (separate huts with |)"),
                self.choice("advanced_entity","Entity RNG/cache profile", &["Controlled fresh empty-cache","Unavailable"]),
                self.field("advanced_entity_base","Controlled external entity seed base (sequential constructors; LAB only)"),
                self.field("advanced_local_difficulty","Declared clamped local difficulty 0..1 for mixed species; blank means unknown"),
                self.choice("advanced_halloween","Declared calendar Halloween state (not game time)", &["false","true"]),
                self.field("advanced_slime_seed","Actual world seed for DEFAULT/Plains Slimes; blank means unknown (separate from reset seed)"),
                self.field("arithmetic_request","Advanced JSON override / registered template (builder uses built-in profile)"),
                self.action(7,"Choose advanced JSON…",Message::ArithmeticBrowse,!self.busy(),false),
                text("Reset region & state ensemble").size(18).color(FOCUS),
                self.field("quad_seed","Numeric world seed (signed64)"),
                self.field("quad_center","Reset center block X,Z (floor divided by1280)"),
                self.field("quad_radius","Mansion region radius0..1"),
                self.field("quad_low","First raw advance0..1000"),
                self.field("quad_high","Last raw advance inclusive; at most32 total trajectories"),
                self.field("advanced_globals","Joint global internal48 states, comma separated; equal-weight declared ensemble")].spacing(16).into();
        }
        if self.arithmetic() {
            return column![text("Quad Witch").size(26),
                self.choice("quad_kind","Workflow", &["Input schedules","Perimeter request","Perimeter search","Arithmetic request"]),
                text(if d.values["quad_kind"]=="Perimeter search" {"Finite reset-region/advance/height candidates in a sealed dark perimeter. Conditional modeled insertions; no sustained yield or natural-quad validation."} else if d.values["quad_kind"]=="Perimeter request" {"Declared perimeter pass; explicit light/collision facts required. Natural quad-hut validity and yield optimization remain unvalidated."} else {"Input schedules only: witches, scores and full-pass consumption are not predicted."}).size(13).color(CAUTION),
                self.quad_form()
            ].spacing(16).into();
        }
        let mut form = column![
            text(MODES[self.mode]).size(18),
            text(match self.mode {
                0 => "Choose a species and player count. Search compares locations and terrain clearance.",
                1 => "Choose your ore and required drops. Search finds a matching mining location.",
                2 => "Find a village and portal placement. Review the complete preparation plan before building.",
                _ => "Find a Pigman portal placement from your world seed. A saved world is optional.",
            })
                .color(MUTED)
                .size(13)
        ]
        .spacing(16);
        match self.mode {
            0 => {
                form = form
                    .push(self.choice(
                        "mob",
                        "Species",
                        &[
                            "witch", "creeper", "skeleton", "zombie", "spider", "enderman", "slime",
                        ],
                    ))
                    .push(
                        row![
                            self.field("players_min", "Minimum players"),
                            self.field("players_max", "Maximum players")
                        ]
                        .spacing(12),
                    )
            }
            1 => {
                form = form
                    .push(self.choice(
                        "ore",
                        "Ore",
                        &["diamond", "coal", "emerald", "quartz", "lapis", "redstone"],
                    ))
                    .push(
                        row![
                            self.field("level", "Fortune level (0–3)"),
                            self.field("target", "Minimum items per ore")
                        ]
                        .spacing(12),
                    )
            }
            2 => {
                form = form
                    .push(text("Build needs 24 doors and 300 adult villagers.").size(14))
                    .push(self.field("world", "Saved Overworld census (optional, read-only)"))
                    .push(self.action(7, "Choose saved world…", Message::Browse(false), !self.busy(), false))
                    .push(
                        text("A linked Nether receiver is required; collection is not included.")
                            .color(CAUTION)
                            .size(13),
                    )
            }
            _ => {
                form = form
                    .push(self.choice(
                        "difficulty",
                        "Difficulty (1 easy / 2 normal / 3 hard)",
                        &["1", "2", "3"],
                    ))
                    .push(self.choice(
                        "successes",
                        "Minimum passing checks",
                        &["1/3", "2/3", "3/3"],
                    ))
                    .push(
                        text("2/3 and 3/3 are rarer; no guaranteed rate increase.")
                            .size(12)
                            .color(MUTED),
                    )
                    .push(self.field("world", "Saved Overworld (optional, read-only)"))
                    .push(self.action(
                        7,
                        "Choose saved world…",
                        Message::Browse(false),
                        !self.busy(),
                        false,
                    ))
            }
        }
        form = form.push(self.field("max_clearance", "Maximum terrain blocks to clear (0 = clear-only)"));
        if self.mode == 2 || self.mode == 3 {
            form = form.push(text("Seed terrain: Java 1.12.2 · Overworld · Default generation · structures on. Decoration and existing-world changes require inspection.").size(12).color(CAUTION));
        }
        form = form.push(self.action(
            4,
            if d.advanced {
                "▾ Advanced"
            } else {
                "▸ Advanced"
            },
            Message::Advanced,
            true,
            false,
        ));
        let amount = sample(&self.reveal);
        if amount > 0.001 {
            let mut advanced =
                column![self.field("radius", "Manhattan radius (80-chunk regions)")].spacing(12);
            if self.mode == 0 {
                advanced =
                    advanced.push(self.field("bound", "Minimum random Y bound (16–256, step 16)"));
            }
            if self.mode == 1 {
                advanced = advanced.push(self.field("advances", "Maximum RNG advances (0–1000)"));
            }
            if self.mode == 3 {
                let mut trace = checkbox(d.trace).label("Trace mode: measured advances");
                if !self.busy() {
                    trace = trace.on_toggle(Message::Trace);
                }
                advanced = advanced.push(focus::wrap(
                    trace,
                    "trace",
                    if !self.busy() {
                        focus::activate(Message::Trace(!d.trace))
                    } else {
                        vec![]
                    },
                ));
                if d.trace {
                    advanced =
                        advanced.push(self.field("advances", "Measured extra RNG calls (0–1000)"));
                }
            }
            form = form.push(advanced);
        }

        form=form.push(text("Prepared-world evidence varies by mode. Survival construction and rates remain unverified.").size(12).color(CAUTION));
        form.into()
    }
    fn arithmetic_result(&self) -> Element<'_, Message> {
        let d = &self.drafts[self.mode];
        let mut content = column![text(if self.mode == ADVANCED_WITCH {"Advanced Witch conditional results"} else {"Quad Witch result — no birth forecast"}).size(20)].spacing(12);
        if let Some(result) = &d.result {
            if d.dirty { content=content.push(text("Input changed. Run again before exporting.").color(CAUTION)); }
            content=content.push(text(&result.plan).size(13).font(iced::Font::MONOSPACE));
        } else {content=content.push(text("No result. Run an explicit request; unavailable never means zero births."));}
        content.into()
    }
    fn search_action<'a>(&'a self, label: &'a str, primary: bool) -> Element<'a, Message> {
        if self.worker.is_some() {
            self.action(5, if self.cancelling.is_some() { "Cancelling…" } else { "Cancel" },
                Message::Cancel, self.cancelling.is_none(), false)
        } else {
            self.action(5, label, Message::Search(false), !self.busy(), primary)
        }
    }
    fn motion_controls(&self) -> widget::Row<'_, Message> {
        row![
            Space::new().width(Fill),
            focus::wrap(
                checkbox(self.reduced)
                    .label("Reduced motion")
                    .on_toggle(Message::Reduced),
                "motion",
                focus::activate(Message::Reduced(!self.reduced))
            ),
            focus::wrap(
                pick_list([1.0, 1.5, 2.0], Some(self.scale), Message::Scale),
                "scale",
                vec![
                    (
                        iced::keyboard::Key::Named(iced::keyboard::key::Named::ArrowRight),
                        Message::Scale(if self.scale < 1.5 { 1.5 } else { 2.0 })
                    ),
                    (
                        iced::keyboard::Key::Named(iced::keyboard::key::Named::ArrowLeft),
                        Message::Scale(if self.scale > 1.5 { 1.5 } else { 1.0 })
                    )
                ]
            )
        ]
        .spacing(12)
        .align_y(iced::Alignment::Center)
    }
    fn view(&self) -> Element<'_, Message> {
        widget::responsive(|size| self.layout(size)).into()
    }
    fn layout(&self, size: iced::Size) -> Element<'_, Message> {
        let compact = size.height < 600.0;
        let inset = if compact { 12 } else { 24 };
        let mut tabs = row![].spacing(8);
        for (i, mode) in MODES.iter().enumerate() {
            let t = sample(&self.tabs[i]);
            let h = sample(&self.hover[i]);
            let dense = compact && !self.arithmetic();
            let b = button(text(*mode).size(if dense { 12 } else { 15 }))
                .padding(if dense { [6, 8] } else { [10, 12] })
                .on_press_maybe((!self.busy()).then_some(Message::Mode(i)))
                .style(move |_, status| button::Style {
                    background: Some(blend(SURFACE, SELECTED, (t + 0.12 * h).min(1.0)).into()),
                    text_color: if t > 0.5 { ACCENT } else { MUTED },
                    border: iced::Border {
                        color: if t > 0.5 || status == button::Status::Hovered {
                            FOCUS
                        } else {
                            SURFACE
                        },
                        width: if t > 0.5 { 2.0 } else { 1.0 },
                        radius: 7.0.into(),
                    },
                    ..Default::default()
                });
            let mut keys = if !self.busy() {
                focus::activate(Message::Mode(i))
            } else {
                vec![]
            };
            if !self.busy() {
                keys.push((
                    iced::keyboard::Key::Named(iced::keyboard::key::Named::ArrowRight),
                    Message::Mode((i + 1) % MODES.len()),
                ));
                keys.push((
                    iced::keyboard::Key::Named(iced::keyboard::key::Named::ArrowLeft),
                    Message::Mode((i + MODES.len() - 1) % MODES.len()),
                ));
            }
            tabs = tabs.push(focus::wrap(
                mouse_area(b)
                    .on_enter(Message::Hover(i, true))
                    .on_exit(Message::Hover(i, false)),
                format!("tab-{i}"),
                keys,
            ));
        }
        let brand: Element<_> = if self.arithmetic() {
            row![
                column![text("RNG Manipulation Tool").size(24), text("World RNG planning · Minecraft Java 1.12.2").size(12).color(MUTED)].spacing(4),
                Space::new().width(Fill),
                text("THREADSTONE").size(11).color(FOCUS)
            ].into()
        } else {
            row![
                container(text("R").size(15).color(ON_ACTION)).padding([4, 8]).style(|_| container::Style {
                    background: Some(ACTION.into()), border: iced::border::rounded(7), ..Default::default()
                }),
                text("RNG Finder").size(19),
                text("Java 1.12.2").size(12).color(MUTED)
            ].spacing(9).align_y(iced::Alignment::Center).into()
        };
        let header = container(column![brand, tabs.wrap()].spacing(if compact { 6 } else { 14 }))
            .width(Fill)
            .padding([if compact && !self.arithmetic() { 6 } else { 12 }, inset])
            .style(|_| container::Style { background: Some(SURFACE.into()), ..Default::default() });
        if !self.arithmetic() {
            return self.workbench_layout(size, header.into());
        }
        let steps = ["01  Set up", "02  Search & compare", "03  Review & export"];
        let mut navigation = row![].spacing(12);
        for (step, label) in steps.iter().enumerate() {
            let message = Message::Workflow(step);
            navigation = navigation.push(focus::wrap(
                button(text(*label).color(if self.workflow == step { FOCUS } else { MUTED }))
                    .on_press(message.clone()).padding([10, 14])
                    .style(move |_, status| button::Style {
                        background: Some(if self.workflow == step { SURFACE } else { BG }.into()),
                        text_color: if self.workflow == step { FOCUS } else { MUTED },
                        border: iced::Border { color: if self.workflow == step || status == button::Status::Hovered { FOCUS } else { BG }, width: 1.0, radius: 7.0.into() },
                        ..Default::default()
                    }),
                format!("workflow-{step}"), focus::activate(message)));
        }
        let content = if self.workflow == 0 { self.settings() } else { self.arithmetic_result() };
        let content = container(content).padding(if compact { 16 } else { 24 }).width(Fill).style(panel);
        let mut body = column![].spacing(12);
        if let Some(error) = &self.error {
            body = body.push(container(text(error).color(CAUTION).size(14)).padding(16).width(Fill).style(panel));
        }
        let body = scrollable(body.push(content)).id("panels").height(Fill);
        let ready = self.drafts[self.mode].can_export() && !self.busy();
        let search = self.search_action(
            if self.mode == ADVANCED_WITCH { "Run Advanced Witch" } else { "Run Quad Witch" },
            self.workflow != 2 || !ready,
        );
        let toolbar = row![search, Space::new().width(Fill), self.action(9,"Export…",Message::Browse(true),ready,self.workflow == 2)].spacing(12);

        let status = if self.worker.is_some() {
            format!("{}   •   {}s", self.stage, self.started.elapsed().as_secs())
        } else {
            self.stage.clone()
        };
        let status = if compact && status.chars().count() > 65 {
            format!("{}…", status.chars().take(64).collect::<String>())
        } else {
            status
        };
        let status_text = text(status).size(12).color(MUTED);
        let controls = self.motion_controls();
        let footer: Element<_> = if compact {
            column![status_text, controls].spacing(6).into()
        } else {
            row![container(status_text).width(Fill), controls]
                .spacing(14)
                .align_y(iced::Alignment::Center)
                .into()
        };
        column![
            header,
            container(navigation.wrap()).padding([8, inset]),
            container(container(body).max_width(1200)).center_x(Fill).padding([12, inset]).height(Fill),
            container(toolbar).padding([12, inset]).style(panel),
            container(footer).padding([8, inset])
        ]
        .into()
    }
}

fn main() -> Result<std::process::ExitCode, iced::Error> {
    let mut terrain = None;
    match std::env::args_os().nth(1).as_deref().and_then(|arg| arg.to_str()) {
        Some(option @ ("--registered-terrain" | "--preflight-registered-terrain")) => {
            let args: Vec<_> = std::env::args_os().skip(2).collect();
            match registered_terrain::Session::configure(&args) {
                Ok(session) if option == "--preflight-registered-terrain" => {
                    #[cfg(target_os = "linux")]
                    return Ok(session.preflight());
                    #[cfg(not(target_os = "linux"))]
                    {
                        eprintln!("Registered terrain requires Linux.");
                        return Ok(std::process::ExitCode::FAILURE);
                    }
                }
                Ok(session) => terrain = Some(session),
                Err(error) => {
                    eprintln!("{error}");
                    return Ok(std::process::ExitCode::FAILURE);
                }
            }
        }
        Some(option @ ("--registered-terrain-worker" | "--registered-terrain-export")) => {
            let args: Vec<_> = std::env::args_os().skip(2).collect();
            let result = if option == "--registered-terrain-worker" {
                registered_terrain::serve_search(&args)
            } else {
                registered_terrain::serve_export(&args)
            };
            return Ok(result.unwrap_or_else(|error| {
                eprintln!("{error}");
                std::process::ExitCode::FAILURE
            }));
        }
        Some("--registered-witch" | "--registered-witch-worker" | "--preflight-registered-witch") => {
            #[cfg(not(feature = "registered-witch"))]
            {
                eprintln!("Rebuild the desktop with --features registered-witch.");
                return Ok(std::process::ExitCode::FAILURE);
            }
            #[cfg(feature = "registered-witch")]
            {
                let args: Vec<_> = std::env::args().skip(2).collect();
                let option = std::env::args().nth(1);
                let result = if option.as_deref() == Some("--preflight-registered-witch") {
                    registered::preflight(&args).map(Some)
                } else if option.as_deref() == Some("--registered-witch-worker") {
                    registered::serve(&args).map(Some)
                } else {
                    registered::configure(&args).map(|_| None)
                };
                match result {
                    Ok(Some(code)) => return Ok(code),
                    Ok(None) => (),
                    Err(error) => {
                        eprintln!("{error}");
                        return Ok(std::process::ExitCode::FAILURE);
                    }
                }
            }
        }
        Some("--preflight") => return Ok(preflight::run()),
        Some("--export-worker") => return Ok(worker::export_worker()),
        Some("--batch-worker") => return Ok(rng_batch::serve()),
        Some("--witch-worker") => return Ok(rng_witch::serve()),
        Some("--world-worker") => return Ok(worker::inspect_world()),
        _ => {}
    }
    if std::env::args_os().any(|argument| argument == "--version") {
        println!("rng-finder-desktop {} source {} Java 1.12.2\nModes: {}\nBackend: {}",
            env!("CARGO_PKG_VERSION"), env!("RNG_BUILD_REVISION"), MODES.join(", "), worker::tool_dir().display());
        println!("Arithmetic request: {}", worker::arithmetic_request().display());
        return Ok(std::process::ExitCode::SUCCESS);
    }
    let title = concat!("World RNG Finder — ", env!("RNG_BUILD_REVISION"));
    #[cfg(feature = "registered-witch")]
    let title = if registered::active() { concat!("World RNG Finder — Registered Witch — ", env!("RNG_BUILD_REVISION")) } else { title };
    let title = if terrain.is_some() { concat!("World RNG Finder — Registered Terrain — ", env!("RNG_BUILD_REVISION")) } else { title };
    iced::application(move || App::with_terrain(terrain.clone()), App::update, App::view)
        .title(title)
        .theme(|_: &App| {
            Theme::custom(
                "Threadstone dusty rose",
                iced::theme::Palette {
                    background: BG,
                    text: INK,
                    primary: ACCENT,
                    success: FOCUS,
                    danger: CAUTION,
                    warning: CAUTION,
                },
            )
        })
        .subscription(App::subscription)
        .scale_factor(|a: &App| a.scale as f32)
        .default_font(iced::Font::with_name("Noto Sans"))
        .window_size((1120.0, 820.0))
        .window(iced::window::Settings {
            size: iced::Size::new(1120.0, 820.0),
            min_size: Some(iced::Size::new(760.0, 600.0)),
            ..Default::default()
        })
        .run()?;
    Ok(std::process::ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;
    // Java compilation and pinned runtime verification can outlast a short
    // polling loop during a parallel build. Keep cancellation tests separate.
    fn await_witch_calculation(app: &mut App) {
        let deadline = Instant::now() + Duration::from_secs(65);
        while app.worker.is_some() {
            let _ = app.update(Message::Tick);
            assert!(Instant::now() < deadline, "Witch worker timed out at {}", app.stage);
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[cfg(unix)]
    #[test]
    fn session_is_private_and_removed_on_exit() {
        use std::os::unix::fs::PermissionsExt;
        let app = App::new();
        let path = app.session.clone();
        assert_eq!(path.metadata().unwrap().permissions().mode() & 0o077, 0);
        drop(app);
        assert!(!path.exists());
    }

    #[test]
    fn ordinary_export_uses_selected_bytes_and_rechecks_dirty_state() {
        fn finish(app: &mut App) {
            for _ in 0..500 {
                let _ = app.update(Message::Tick);
                if app.worker.is_none() { return; }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("Export timed out");
        }
        let mut app = App::new();
        let source = app.session.join("selected");
        let dest = app.session.join("export");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::create_dir(&dest).unwrap();
        let name = "rng-combined.litematic";
        let plan = "rng-finder-plan.txt";
        std::fs::write(source.join(name), b"test").unwrap();
        std::fs::write(source.join(plan), b"plan").unwrap();
        app.drafts[0].result = Some(Candidate {
            expected_sha256: Some(BTreeMap::from([
                (name.into(), "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08".into()),
                (plan.into(), "64879f7d6b960a01909762d911a32d4582c20010c5641ee90278b644a9e3b525".into()),
            ])),
            directory: source.clone(), plan: "plan".into(), coordinates: vec![],
            requirements: vec![], region: vec![], index: 0,
        });
        app.drafts[0].dirty = true;
        let _ = app.update(Message::Folder(true, Some(dest.clone())));
        assert!(app.worker.is_none());
        app.drafts[0].dirty = false;
        let candidate = app.drafts[0].result.as_mut().unwrap();
        let hashes = candidate.expected_sha256.take();
        let _ = app.update(Message::Folder(true, Some(dest.clone())));
        assert!(app.worker.is_none());
        assert!(app.error.as_ref().unwrap().contains("hashes missing"));
        app.drafts[0].result.as_mut().unwrap().expected_sha256 = hashes;
        // The unit-test harness replaces main(). Test the production entry point
        // separately with the executable built by Cargo's integration tests.
        if std::env::var_os("RNG_EXPORT_WORKER").is_none()
            && std::env::var_os("RNG_PYTHON_EXPORT").as_deref() != Some("1".as_ref())
        {
            let request = json!({"action":"export", "expected_sha256": {}});
            let command = worker::worker_command(&worker::tool_dir(), &request).unwrap();
            assert_eq!(command.get_program(), std::env::current_exe().unwrap().as_os_str());
            assert_eq!(command.get_args().next(), Some("--export-worker".as_ref()));
            return;
        }
        {
            std::fs::write(source.join(plan), b"changed").unwrap();
            let _ = app.update(Message::Folder(true, Some(dest.clone())));
            finish(&mut app);
            assert!(app.error.as_deref().unwrap().contains("Candidate changed"));
            assert_eq!(dest.read_dir().unwrap().count(), 0);
            std::fs::write(source.join(plan), b"plan").unwrap();
        }
        let _ = app.update(Message::Folder(true, Some(dest.clone())));
        // Race cancellation with a successful write whose event is still queued.
        for _ in 0..500 {
            if app.worker.as_mut().unwrap().finished() { break; }
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = app.update(Message::Cancel);
        finish(&mut app);
        assert!(app.stage.starts_with("Saved files:"), "{}", app.stage);
        assert!(app.error.is_none(), "{:?}", app.error);
        assert_eq!(std::fs::read(dest.join(name)).unwrap(), b"test");
        assert_eq!(std::fs::read(dest.join(plan)).unwrap(), b"plan");
    }

    #[test]
    fn saved_world_event_routes_per_mode_and_invalidates_results() {
        let mut app=App::new();
        app.drafts[3].values.insert("world".into(),"gold-copy".into());
        let _=app.update(Message::Mode(2));
        app.accept_world("iron-copy".into(),"12345".into());
        assert_eq!(app.drafts[2].values["world"],"iron-copy");
        assert_eq!(app.drafts[3].values["world"],"gold-copy");
        assert_eq!(app.request(false)["values"]["world"],"iron-copy");
        assert!(app.drafts.iter().all(|d|d.dirty && !d.can_export()));
        let _=app.update(Message::Mode(3));
        app.accept_world("gold-new".into(),"12345".into());
        assert_eq!(app.drafts[2].values["world"],"iron-copy");
        assert_eq!(app.drafts[3].values["world"],"gold-new");
    }
    #[test]
    fn saved_world_path_edit_makes_only_that_mode_stale() {
        let mut app=App::new();let _=app.update(Message::Mode(2));
        for draft in &mut app.drafts {draft.dirty=false;}
        for mode in [2,3] {
            app.drafts[mode].result=Some(Candidate {expected_sha256:None,plan:"previous".into(),coordinates:vec![],requirements:vec![],region:vec![],index:0,directory:app.session.clone()});
            assert!(app.drafts[mode].can_export());
        }
        let _=app.update(Message::Input("world","different-iron-copy".into()));
        assert!(app.drafts[2].dirty);assert!(!app.drafts[3].dirty);
        assert!(!app.drafts[2].can_export());assert!(app.drafts[3].can_export());
        assert_eq!(app.request(false)["values"]["world"],"different-iron-copy");
    }
    #[test]
    fn local_validation_reveals_setup_from_review() {
        let mut app = App::new();
        let _ = app.update(Message::Workflow(2));
        let _ = app.update(Message::Search(false));
        assert_eq!(app.workflow, 0);
        assert!(app.error.as_ref().unwrap().contains("seed"));
        let _ = app.update(Message::Mode(QUAD_WITCH));
        app.drafts[QUAD_WITCH].values.insert("quad_high".into(), "invalid".into());
        let _ = app.update(Message::Workflow(2));
        let _ = app.update(Message::Search(false));
        assert_eq!(app.workflow, 0);
        assert!(app.error_field.is_some());
        assert!(app.worker.is_none());
    }
    #[test]
    fn coordinate_preview_preserves_negative_positions_and_overlaps() {
        let points = vec![Coordinate {label:"Build".into(),xyz:["-16".into(),"64".into(),"-32".into()]},
            Coordinate {label:"AFK".into(),xyz:["16".into(),"80".into(),"0".into()]},
            Coordinate {label:"Target".into(),xyz:["16".into(),"64".into(),"0".into()]}];
        let preview = coordinate_preview(&points);
        assert!(preview.contains("X -16.0..16.0"));
        assert!(preview.contains("Z -32.0..0.0"));
        assert!(preview.contains('*'));
        assert!(preview.contains("C Target"));
    }
    #[test]
    fn arithmetic_example_uses_the_current_checkout() {
        let root = App::new().session.join("owner");
        assert_eq!(worker::arithmetic_request_for(&root),root.join("tools/rng_finder/examples/arithmetic.json"));
    }
    #[test]
    fn quad_perimeter_search_cap_positive_export_and_cancel() {
        let mut app=App::new();let _=app.update(Message::Mode(QUAD_WITCH));
        let _=app.update(Message::Input("quad_kind","Perimeter search".into()));
        let path=worker::tool_dir().join("examples/example-positive-search.json");
        let _=app.update(Message::Input("arithmetic_request",path.display().to_string()));
        let _=app.update(Message::Input("quad_low","9".into()));let _=app.update(Message::Input("quad_high","9".into()));
        assert_eq!(app.request(false)["action"],"quad_perimeter_search");
        let _=app.update(Message::Search(false));
        await_witch_calculation(&mut app);
        assert!(app.error.is_none(),"{:?}",app.error);assert!(app.drafts[QUAD_WITCH].can_export());
        let result=app.drafts[QUAD_WITCH].result.as_ref().unwrap();
        let data:Value=serde_json::from_str(&std::fs::read_to_string(result.directory.join("pass-result.json")).unwrap()).unwrap();
        assert_eq!(data["best"]["row"]["modeled_insertions"],4);assert_eq!(data["evaluated_candidates"],2);assert_eq!(data["score_validated"],false);
        let export=app.session.join("search-export");std::fs::create_dir(&export).unwrap();let _=app.update(Message::Folder(true,Some(export.clone())));
        for _ in 0..500 {let _=app.update(Message::Tick);if app.worker.is_none(){break;}std::thread::sleep(Duration::from_millis(10));}
        assert!(app.error.is_none(),"{:?}",app.error);assert!(export.join("pass-result.json").is_file());
        let mut invalid:Value=serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();invalid["search"]["radius"]=json!(2);invalid["search"]["advance_end"]=json!(12);
        let invalid_path=app.session.join("oversized.json");std::fs::write(&invalid_path,invalid.to_string()).unwrap();
        let _=app.update(Message::Input("arithmetic_request",invalid_path.display().to_string()));let _=app.update(Message::Input("quad_search","Region radius".into()));let _=app.update(Message::Input("quad_radius","2".into()));let _=app.update(Message::Input("quad_high","12".into()));let _=app.update(Message::Search(false));
        assert!(app.worker.is_none());assert_eq!(app.error_field.as_deref(),Some("arithmetic_request"));
        let path=worker::tool_dir().join("examples/example-positive-search.json");let _=app.update(Message::Input("arithmetic_request",path.display().to_string()));
        let _=app.update(Message::Input("quad_search","Known region".into()));let _=app.update(Message::Input("quad_high","9".into()));let _=app.update(Message::Search(false));let _=app.update(Message::Cancel);
        for _ in 0..500 {let _=app.update(Message::Tick);if app.worker.is_none(){break;}std::thread::sleep(Duration::from_millis(10));}
        assert!(app.worker.is_none());assert!(!app.drafts[QUAD_WITCH].can_export());assert!(app.drafts[QUAD_WITCH].result.is_none());
    }
    #[test]
    fn quad_perimeter_request_runs_and_exports() {
        let mut app=App::new();let _=app.update(Message::Mode(QUAD_WITCH));
        let _=app.update(Message::Input("quad_kind","Perimeter request".into()));
        let path=worker::tool_dir().join("examples/example-request.json");
        let _=app.update(Message::Input("arithmetic_request",path.display().to_string()));
        assert_eq!(app.request(false)["action"],"quad_perimeter");
        let _=app.update(Message::Search(false));
        await_witch_calculation(&mut app);
        assert!(app.error.is_none(),"{:?}",app.error);assert!(app.drafts[QUAD_WITCH].can_export());
        let result=app.drafts[QUAD_WITCH].result.as_ref().unwrap();
        let data:Value=serde_json::from_str(&std::fs::read_to_string(result.directory.join("pass-result.json")).unwrap()).unwrap();
        assert_eq!(data["witch_insertions"],0);assert_eq!(data["declared_chunks"].as_array().unwrap().len(),225);
        let export=app.session.join("perimeter-export");std::fs::create_dir(&export).unwrap();
        let _=app.update(Message::Folder(true,Some(export.clone())));
        for _ in 0..500 {let _=app.update(Message::Tick);if app.worker.is_none(){break;}std::thread::sleep(Duration::from_millis(10));}
        assert!(app.error.is_none(),"{:?}",app.error);assert!(export.join("pass-result.json").is_file());
    }
    #[test]
    fn quad_form_schedules_exports_and_invalidates_without_mob_seed() {
        let mut app=App::new();let _=app.update(Message::Mode(QUAD_WITCH));
        for (key,value) in [("quad_hut1","145,215;2320,68,3440,2328,74,3446"),("quad_provenance","Declared seed3 box"),("quad_search","Region radius"),("quad_radius","1"),("quad_high","2")] {
            let _=app.update(Message::Input(key,value.into()));
        }
        let _=app.update(Message::Search(false));assert!(app.worker.is_some());
        for _ in 0..500 {let _=app.update(Message::Tick);if app.worker.is_none(){break;}std::thread::sleep(Duration::from_millis(10));}
        assert!(app.error.is_none(),"{:?}",app.error);assert!(app.drafts[QUAD_WITCH].can_export());
        let result=app.drafts[QUAD_WITCH].result.as_ref().unwrap();
        let data:Value=serde_json::from_str(&std::fs::read_to_string(result.directory.join("quad-schedule.json")).unwrap()).unwrap();
        assert_eq!(data["schedules"].as_array().unwrap().len(),27);
        let export=app.session.join("export");std::fs::create_dir(&export).unwrap();
        let _=app.update(Message::Folder(true,Some(export.clone())));
        for _ in 0..500 {let _=app.update(Message::Tick);if app.worker.is_none(){break;}std::thread::sleep(Duration::from_millis(10));}
        assert!(app.error.is_none(),"{:?}",app.error);assert!(export.join("quad-schedule.txt").is_file());
        let _=app.update(Message::Input("quad_seed","4".into()));assert!(!app.drafts[QUAD_WITCH].can_export());
        let _=app.update(Message::Input("quad_radius","8".into()));let _=app.update(Message::Input("quad_high","1000".into()));
        let _=app.update(Message::Search(false));assert!(app.worker.is_none());assert_eq!(app.error_field.as_deref(),Some("quad_high"));
        let _=app.update(Message::Mode(0));assert!(app.shared["seed"].is_empty());assert!(app.drafts[0].result.is_none());
    }
    #[test]
    fn quad_schedule_cancel_rejects_late_result() {
        let mut app=App::new();let _=app.update(Message::Mode(QUAD_WITCH));
        let _=app.update(Message::Input("quad_hut1","145,215;2320,68,3440,2328,74,3446".into()));
        let _=app.update(Message::Input("quad_provenance","Declared capture".into()));
        let _=app.update(Message::Search(false));let _=app.update(Message::Cancel);
        for _ in 0..500 {let _=app.update(Message::Tick);if app.worker.is_none(){break;}std::thread::sleep(Duration::from_millis(10));}
        assert!(app.worker.is_none());assert!(!app.drafts[QUAD_WITCH].can_export());assert!(app.drafts[QUAD_WITCH].result.is_none());
    }
    #[test]
    fn arithmetic_runs_without_world_seed_and_invalidates_stale_export() {
        let mut app=App::new();
        let _=app.update(Message::Mode(QUAD_WITCH));
        let _=app.update(Message::Input("quad_kind","Arithmetic request".into()));
        let source=PathBuf::from(&app.drafts[QUAD_WITCH].values["arithmetic_request"]);
        let mut request:Value=serde_json::from_str(&std::fs::read_to_string(source).unwrap()).unwrap();
        request["events"]=json!([{"id":"jdk-zero","type":"next_int_unbounded","owner":"world","entry_state":"25214903917"}]);
        let path=app.session.join("explicit.json");std::fs::write(&path,request.to_string()).unwrap();
        let _=app.update(Message::Input("arithmetic_request",path.display().to_string()));
        let _=app.update(Message::Search(false));
        assert!(app.worker.is_some());assert!(app.shared["seed"].is_empty());
        let _=app.update(Message::Input("arithmetic_request","changed-during-run".into()));
        let _=app.update(Message::Mode(1));
        assert_eq!(app.mode,QUAD_WITCH);assert_eq!(app.drafts[QUAD_WITCH].values["arithmetic_request"],path.display().to_string());
        for _ in 0..500 {
            let _=app.update(Message::Tick);
            if app.worker.is_none(){break;}
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(app.error.is_none(),"{:?}",app.error);
        assert!(app.drafts[QUAD_WITCH].can_export());
        assert!(app.drafts[QUAD_WITCH].result.as_ref().unwrap().plan.contains("-1155484576"));
        let export=app.session.join("export");std::fs::create_dir(&export).unwrap();
        let _=app.update(Message::Folder(true,Some(export.clone())));
        for _ in 0..500 {
            let _=app.update(Message::Tick);
            if app.worker.is_none(){break;}
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(app.error.is_none(),"{:?}",app.error);
        assert!(export.join("arithmetic-result.json").is_file());
        assert!(std::fs::read_to_string(export.join("arithmetic-result.txt")).unwrap().contains("-1155484576"));
        std::fs::write(&path,"changed external input").unwrap();let _=app.update(Message::Tick);
        assert!(!app.drafts[QUAD_WITCH].can_export());
        let _=app.update(Message::Input("arithmetic_request","new-input.json".into()));
        assert!(!app.drafts[QUAD_WITCH].can_export());
        let _=app.update(Message::Mode(0));assert!(app.drafts[0].result.is_none());
        assert!(app.drafts[QUAD_WITCH].result.is_some());
    }
    #[test]
    fn quad_witch_navigation_keeps_conventional_mob_separate() {
        let mut app=App::new();
        let mob=app.request(false);
        assert_eq!(mob["mode"],"Mob");assert_eq!(mob["action"],"search");
        let _=app.update(Message::Mode(QUAD_WITCH));
        assert!(app.arithmetic());assert_eq!(app.request(false)["action"],"quad_schedule");
        let _=app.update(Message::Input("arithmetic_request","quad-only.json".into()));
        for mode in 0..MODES.len() {
            let _=app.update(Message::Mode(mode));assert_eq!(app.mode,mode);
        }
        let _=app.update(Message::Mode(0));assert!(!app.arithmetic());
        assert_eq!(app.request(false),mob);
        assert_eq!(app.drafts[QUAD_WITCH].values["arithmetic_request"],"quad-only.json");
    }
    #[test]
    fn advanced_witch_runs_exports_and_cancels() {
        let mut app=App::new();let _=app.update(Message::Mode(ADVANCED_WITCH));
        let _=app.update(Message::Search(false));
        await_witch_calculation(&mut app);
        assert!(app.worker.is_none());assert!(app.error.is_none(),"{:?}",app.error);
        assert!(app.drafts[ADVANCED_WITCH].can_export());
        assert!(app.drafts[ADVANCED_WITCH].result.as_ref().unwrap().plan.contains("ensemble_mean"));
        let result=app.drafts[ADVANCED_WITCH].result.as_ref().unwrap();
        let data: Value=serde_json::from_slice(&std::fs::read(result.directory.join("pass-result.json")).unwrap()).unwrap();
        assert_eq!(data["candidates"].as_array().unwrap().len(),2);
        assert_eq!(data["candidates"][0]["ensemble_mean"].as_f64(),Some(4.0));
        assert_eq!(data["candidates"][1]["ensemble_mean"].as_f64(),Some(0.0));
        assert!(data["request"]["scenes"].as_array().unwrap().iter().all(|scene|scene["huts"].as_array().unwrap().is_empty()));
        let _=app.update(Message::Input("quad_seed","4".into()));
        assert!(!app.drafts[ADVANCED_WITCH].can_export());
        let _=app.update(Message::Search(false));let _=app.update(Message::Cancel);
        for _ in 0..500 {
            let _=app.update(Message::Tick);
            if app.worker.is_none(){break;}
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(app.worker.is_none());assert!(!app.drafts[ADVANCED_WITCH].can_export());
        assert!(app.drafts[ADVANCED_WITCH].result.is_none());
    }
    #[test]
    fn advanced_witch_route_and_draft_isolation() {
        let mut app=App::new();
        let mob=app.request(false);
        let _=app.update(Message::Mode(QUAD_WITCH));let quad=app.request(false);
        let _=app.update(Message::Mode(ADVANCED_WITCH));
        assert_eq!(app.request(false)["action"],"advanced_witch");
        assert!(app.drafts[ADVANCED_WITCH].values["arithmetic_request"].ends_with("advanced-witch.json"));
        let _=app.update(Message::Input("arithmetic_request","changed.json".into()));
        assert!(app.drafts[ADVANCED_WITCH].dirty);
        let _=app.update(Message::Mode(QUAD_WITCH));assert_eq!(app.request(false),quad);
        let _=app.update(Message::Mode(0));assert_eq!(app.request(false),mob);
    }
    #[test]
    fn arithmetic_cancel_does_not_accept_late_result() {
        let mut app=App::new();let _=app.update(Message::Mode(QUAD_WITCH));
        let _=app.update(Message::Input("quad_kind","Arithmetic request".into()));
        let _=app.update(Message::Search(false));let _=app.update(Message::Cancel);
        for _ in 0..500 {
            let _=app.update(Message::Tick);
            if app.worker.is_none(){break;}
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(app.worker.is_none());assert!(app.drafts[QUAD_WITCH].result.is_none());assert!(!app.drafts[QUAD_WITCH].can_export());
    }
    #[test]
    fn mob_rows_keep_selection_and_sort_exactly() {
        let mut b=MobBatch {id:"a".into(),fingerprint:"settings".into(),values:json!({}),rows:BTreeMap::new(),order:vec![],selected:None,page:0,complete:false,counts:None,enumeration_fraction:0.0,checks_fraction:0.0,selection_locked:false,show_failures:false};
        for (id,distance,region,bound) in [("far",100,[1,0],64),("near",2,[0,0],32),("tie",2,[0,0],16)] {
            b.insert(MobRow {id:id.into(),region,bound,player:[0.5,64.0,0.5],target:[1,63,1],distance_squared_quarters:distance,output_spawn_units:None,clearance_blocks:0,status:"accepted".into(),reason:String::new()});
            b.selection_locked=true;
        }
        assert_eq!(b.order,vec!["tie","near","far"]);
        assert_eq!(b.selected.as_deref(),Some("far"));
        b.insert(b.rows["far"].clone());
        assert_eq!(b.rows.len(),3);
        assert!(!b.matches("old","settings"));
        assert!(!b.matches("a","stale"));
        let mut draft=Draft::new(0);
        draft.result=Some(Candidate {expected_sha256:None,plan:String::new(),coordinates:vec![],requirements:vec![],region:vec![],index:0,directory:PathBuf::new()});
        draft.batch=Some(MobBatch {id:"test".into(),fingerprint:"settings".into(),values:json!({}),rows:b.rows.clone(),order:b.order.clone(),selected:b.selected.clone(),page:0,complete:false,counts:None,enumeration_fraction:0.0,checks_fraction:0.0,selection_locked:false,show_failures:false});
        draft.batch.as_mut().unwrap().rows.get_mut("far").unwrap().status="unchecked".into();
        assert!(!draft.can_export());
        draft.batch.as_mut().unwrap().rows.get_mut("far").unwrap().status="accepted".into();
        assert!(draft.can_export());
        draft.result=None;
        assert!(draft.pending_selection().is_none());
        draft.batch.as_mut().unwrap().complete=true;
        assert_eq!(draft.pending_selection().as_deref(),Some("far"));
        draft.dirty=true;
        assert!(draft.pending_selection().is_none());
        assert!(!draft.can_export());
        // Rendering is paged; metadata retains every modeled result.
        for n in 0..5000 {
            b.insert(MobRow {id:format!("large-{n}"),region:[n,0],bound:64,player:[0.5,64.0,0.5],target:[1,63,1],distance_squared_quarters:n as i64,output_spawn_units:None,clearance_blocks:0,status:"unchecked".into(),reason:String::new()});
        }
        assert_eq!(b.rows.len(),5003);
        assert_eq!(b.order.iter().skip(30).take(30).count(),30);
        let mut app=App::new();
        let old=app.session.join("old-selection");
        std::fs::create_dir(&old).unwrap();
        std::fs::write(old.join("artifact"),"owned temporary bytes").unwrap();
        draft.dirty=false;
        draft.result=Some(Candidate {expected_sha256:None,plan:String::new(),coordinates:vec![],requirements:vec![],region:vec![],index:0,directory:old.clone()});
        draft.batch.as_mut().unwrap().rows.get_mut("near").unwrap().status="unchecked".into();
        app.drafts[0]=draft;
        let _=app.update(Message::SelectMob("near".into()));
        assert!(!old.exists());
        assert!(app.drafts[0].result.is_none());
    }
    #[test]
    fn accepted_output_ranking_filters_failures_and_recommends_best() {
        let mut b=MobBatch {id:"a".into(),fingerprint:"s".into(),values:json!({}),rows:BTreeMap::new(),order:vec![],selected:None,page:0,complete:false,counts:None,enumeration_fraction:0.0,checks_fraction:0.0,selection_locked:false,show_failures:false};
        for (id,distance,output,status) in [("near-low",1,Some(8),"accepted"),("far-high",100,Some(10),"accepted"),("rejected",0,Some(10),"rejected"),("pending",0,Some(10),"unchecked"),("error",0,Some(10),"error")] {
            b.insert(MobRow {id:id.into(),region:[0,0],bound:64,player:[0.5,64.0,0.5],target:[1,63,1],distance_squared_quarters:distance,output_spawn_units:output,clearance_blocks:0,status:status.into(),reason:String::new()});
        }
        assert_eq!(b.best().map(String::as_str),Some("far-high"));
        assert_eq!(b.selected.as_deref(),Some("far-high"));
        let original=b.rows["far-high"].clone();
        let mut checking=original.clone();checking.status="checking".into();b.insert(checking);
        assert_eq!(b.selected.as_deref(),Some("far-high"));
        b.insert(original);
        assert_eq!(b.visible_ids().iter().map(|id|id.as_str()).collect::<Vec<_>>(),vec!["far-high","near-low"]);
        b.show_failures=true;
        assert_eq!(b.visible_ids().len(),2);
        assert!(b.visible_ids().iter().all(|id|matches!(b.rows[*id].status.as_str(),"error"|"rejected")));
        b.selection_locked=true;b.selected=Some("near-low".into());
        let mut improved=b.rows["far-high"].clone();improved.reason="updated".into();b.insert(improved);
        assert_eq!(b.selected.as_deref(),Some("near-low"));
        b.show_failures=false;b.selection_locked=false;
        let mut obstructed=b.rows["far-high"].clone();obstructed.clearance_blocks=1000;b.insert(obstructed);
        assert_eq!(b.best().map(String::as_str),Some("near-low"));
        assert_eq!(b.visible_ids().iter().map(|id|id.as_str()).collect::<Vec<_>>(),vec!["near-low","far-high"]);
        let mut clear=b.rows["far-high"].clone();clear.clearance_blocks=0;b.insert(clear);
        assert_eq!(b.best().map(String::as_str),Some("far-high"));
        assert_eq!(b.rows.len(),5);
        let draft=Draft::new(0);
        assert_eq!(draft.values["max_clearance"],"1000");
    }
    #[test]
    fn shared_edits_invalidate_all_modes_and_preserve_previous_candidate() {
        let mut app = App::new();
        let _ = app.update(Message::Input("seed", "12345".into()));
        assert!(app.drafts.iter().all(|d| d.dirty));
        app.drafts[0].result = Some(Candidate {expected_sha256:None,
            plan: "previous".into(),
            coordinates: vec![],
            requirements: vec![],
            region: vec!["-1".into(), "2".into()],
            index: 4,
            directory: PathBuf::new(),
        });
        app.drafts[0].dirty = false;
        assert_eq!(app.request(true)["values"]["skip"], "5");
        assert_eq!(
            app.request(true)["values"]["exclude_region"],
            json!(["-1", "2"])
        );
        let _ = app.update(Message::Input("bound", "80".into()));
        assert!(app.drafts[0].dirty);
        assert_eq!(app.drafts[0].result.as_ref().unwrap().plan, "previous");
        assert_eq!(app.request(false)["values"]["skip"], "0");
        app.drafts[0].dirty=false;
        let _ = app.update(Message::Input("max_clearance", "0".into()));
        assert!(app.drafts[0].dirty);
        assert!(!app.drafts[0].can_export());
        assert_eq!(app.request(false)["values"]["max_clearance"], "0");
    }
    #[test]
    fn every_tab_invalidates_candidate_on_mode_settings_and_clearance() {
        let mut app=App::new();
        for mode in 0..4 {
            app.mode=mode;
            for key in ["max_clearance", match mode {0=>"players_max",1=>"target",2=>"radius",_=>"successes"}] {
                app.drafts[mode].result=Some(Candidate {expected_sha256:None,plan:"exact".into(),coordinates:vec![],requirements:vec![],region:vec![],index:0,directory:PathBuf::new()});
                app.drafts[mode].dirty=false;
                assert!(app.drafts[mode].can_export());
                let _=app.update(Message::Input(key,"0".into()));
                assert!(!app.drafts[mode].can_export());
                assert_eq!(app.request(false)["mode"],MODES[mode]);
                assert_eq!(app.request(false)["values"][key],"0");
            }
        }
        app.drafts[3].dirty=false;
        let _=app.update(Message::Trace(true));
        assert!(!app.drafts[3].can_export());
        assert_eq!(app.request(false)["values"]["exact"],true);
    }
    #[test]
    fn failed_worker_retains_previous_result() {
        let mut app = App::new();
        app.drafts[0].result = Some(Candidate {expected_sha256:None,
            plan: "previous".into(),
            coordinates: vec![],
            requirements: vec![],
            region: vec![],
            index: 1,
            directory: PathBuf::new(),
        });
        app.start(json!({"action":"invalid"}));
        for _ in 0..200 {
            let _ = app.update(Message::Tick);
            if app.worker.is_none() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(app.worker.is_none());
        assert!(app
            .error
            .as_ref()
            .unwrap()
            .contains("Unknown desktop action"));
        assert_eq!(app.drafts[0].result.as_ref().unwrap().plan, "previous");
        assert!(!app.drafts[0].dirty);
    }
    #[test]
    fn motion_reduction_finishes_animations() {
        let mut app = App::new();
        let _ = app.update(Message::Hover(5, true));
        let _ = app.update(Message::Reduced(true));
        assert!(!app.hover[5].is_animating(Instant::now()));
        assert_eq!(sample(&app.hover[5]), 1.0);
        let _ = app.update(Message::Mode(3));
        assert_eq!(sample(&app.tabs[3]), 1.0);
        assert!(!app.tabs[3].is_animating(Instant::now()));
    }
    #[cfg(unix)]
    #[test]
    fn worker_cancellation_stops_descendants() {
        use std::{fs, thread};
        let directory =
            std::env::temp_dir().join(format!("rng-cancel-test-{}", std::process::id()));
        fs::create_dir(&directory).unwrap();
        let mut command = std::process::Command::new("sh");
        command.args(["-c", "sleep 60 & echo $! > child.pid; wait"]);
        let mut worker = Worker::launch(&directory, command, json!({})).unwrap();
        for _ in 0..100 {
            if directory.join("child.pid").exists() {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        let pid: i32 = fs::read_to_string(directory.join("child.pid"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        worker.cancel();
        for _ in 0..100 {
            if worker.finished() {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert!(worker.finished());
        drop(worker);
        // A terminated child may briefly remain a zombie until the container init reaps it.
        let state = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
        assert!(
            state.is_empty() || state.split_whitespace().nth(2) == Some("Z"),
            "child still running: {state}"
        );
        fs::remove_dir_all(directory).unwrap();
    }
}
