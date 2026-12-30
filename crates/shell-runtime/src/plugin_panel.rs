//! A plugin's drawer panel over the window: the screen of one plugin folder,
//! or quantick's own that manages them, run on the lock scripts' engine and
//! limits, told what the calls it names answer, and the calls a press sends.
//!
//! Contract: the screen names what it reads, `screen({ reads, drawer, press })`.
//! A read is a call whose descriptor says it changes nothing ([`may_read`]),
//! made at most once a second and after a press. A press is the only thing that
//! sends another call, once `quantick_ui_model::plugin_panel` admits it. A
//! fault stops this panel alone, until its files change.
//! No folder or file is read on the window's thread: a thread of its own reads
//! them ([`Disk`]) and the panel goes by the last answer it finished.
//! Owner: `quantick-shell-runtime`.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use quantick_control::registry::CapabilityDescriptor;
use quantick_control_handlers::lock_script::{Files, files_read};
use quantick_control_handlers::plugin_list::{LIST_CAPABILITY_ID, listed};
use quantick_control_wire::lock_script::ANSWERS;
use quantick_stores::plugins::{PluginRegistry, root};
use quantick_strategy::script_runtime::{Script, ScriptFault};
use quantick_ui_model::dock::Intent;
use quantick_ui_model::error::ModelError;
use quantick_ui_model::plugin_panel::{self as model, Drawing};
use quantick_workspace::dock::DockTab;
use serde_json::{Map, Value, json};

use crate::hand_calls::{Hand, HandResult};
use crate::scripts::{PANEL_LIMITS, panel_script_runtime};

/// How long the folders and what was read are trusted.
const LOOK: Duration = Duration::from_secs(1);
/// The most calls one screen reads.
const MAX_READS: usize = 8;

/// The plugin manager's screen.
const MANAGER_JS: &str = include_str!("plugin_manager.js");

/// What the screen is run behind, on the first line of the first file so that
/// every line keeps its number.
const PRELUDE: &str = "var __screen; function screen(s) { __screen = s; } \
     function __reads() { return __screen.reads || []; } \
     function __drawer(view) { return __screen.drawer(view); } \
     function __press(p) { return __screen.press(p.id, p.value, p.view); } ";

/// Whether a panel may make this call to look: one that changes nothing, and
/// whose answer names no account and no server.
#[must_use]
pub fn may_read(call: &CapabilityDescriptor) -> bool {
    fn names_one(schema: &Value) -> bool {
        const KEPT: [&str; 4] = ["account", "accounts", "login", "server"];
        match schema {
            Value::Object(map) => {
                let named = map.get("properties").and_then(Value::as_object);
                named.is_some_and(|of| KEPT.iter().any(|name| of.contains_key(*name)))
                    || map.values().any(names_one)
            }
            Value::Array(all) => all.iter().any(names_one),
            _ => false,
        }
    }
    call.read_only && !names_one(&call.output_schema)
}

/// The host a panel reads and acts on.
pub trait PanelHand: Hand {
    fn plugin_panel(&mut self) -> &mut PluginPanel;

    /// Run `call`, without input, if [`may_read`] admits it: no journal row
    /// and no replay trace.
    ///
    /// # Errors
    /// It may not be read, or the call's own refusal.
    fn read(&mut self, call: &str) -> HandResult;
}

/// What one look at the plugin folders and the script library found.
#[derive(Default)]
pub(crate) struct Disk {
    /// Each plugin with a screen: its button, and its screen's files.
    pub(crate) screens: Vec<(model::Button, Result<Vec<(String, String)>, String>)>,
    /// What `plugin.list` answers.
    pub(crate) list: Value,
    pub(crate) files: Option<Files>,
}

impl Disk {
    /// Waits for the disk: never on the window's thread.
    fn read(library: Option<&str>) -> Self {
        let registry = root().map(PluginRegistry::discover).unwrap_or_default();
        let screens = registry.script_folders();
        let screens = screens.filter(|p| !p.manifest.screen.is_empty());
        let screens = screens.map(|p| {
            let button = model::Button {
                id: p.manifest.id.clone(),
                name: p.manifest.name.clone(),
                glyph: model::glyph(&p.manifest.icon, p.manifest.chip),
                more: Vec::new(),
            };
            (button, p.screen_files().map_err(|why| why.to_string()))
        });
        Self {
            screens: screens.collect(),
            list: serde_json::to_value(listed(&registry)).unwrap_or_default(),
            files: Some(files_read(library)),
        }
    }
}

/// The panel between frames.
#[derive(Default)]
pub struct PluginPanel {
    /// The plugins with a screen.
    folders: Vec<model::Button>,
    chosen: Option<String>,
    /// The plugin whose screen is loaded, and its files by name and text.
    loaded: (String, Vec<(String, String)>),
    /// `None` before a load and once a fault stopped it.
    script: Option<Box<dyn Script>>,
    reads: Vec<String>,
    looked: Option<Instant>,
    /// The strategy library's folder; `None`: the default.
    pub(crate) library: Option<&'static str>,
    disk: Option<Disk>,
    /// The look under way.
    pub(crate) asked: Option<Receiver<Disk>>,
    /// Set while the panel makes a read of its own.
    reading: bool,
    open: bool,
    /// The panel's width and line height, in points.
    size: (f32, f32),
    memo: Value,
    view: Value,
    pub(crate) drawing: Drawing,
    fault: Option<String>,
    refused: Option<String>,
    painted: Rc<RefCell<Painted>>,
}

/// What the painted panel hands back for the next frame.
#[derive(Default)]
struct Painted {
    /// Each area acted on, with a field's or a list's new value.
    acted: Vec<(String, Option<String>)>,
    size: (f32, f32),
    /// The plugin whose button was pressed.
    choose: Option<String>,
}

/// What one frame paints.
#[derive(Clone, Default)]
pub struct Shown {
    /// The buttons of the strip, and whose panel this is, by id and name.
    pub buttons: Vec<model::Button>,
    pub chosen: String,
    pub name: String,
    pub drawing: Drawing,
    /// A fault of the screen, a refused press or shapes left out.
    pub said: Option<String>,
    painted: Rc<RefCell<Painted>>,
}

impl Shown {
    /// The user pressed the area `id`, or gave it `value`.
    pub fn act(&self, id: &str, value: Option<String>) {
        let acted = (id.to_owned(), value);
        self.painted.borrow_mut().acted.push(acted);
    }

    /// The title of `tab`'s drawer when the plugin's panel is in it: its name.
    #[must_use]
    pub fn title(&self, tab: DockTab) -> Option<&str> {
        (tab == DockTab::Plugins).then_some(self.name.as_str())
    }

    /// The button of the plugin `id` was pressed, its panel `open` or not: a
    /// second press closes it, else its panel shows from the next [`shown`] on.
    #[must_use]
    pub fn press_button(&self, id: &str, open: bool) -> Intent {
        if open && id == self.chosen {
            return Intent::Select(DockTab::Plugins);
        }
        self.painted.borrow_mut().choose = Some(id.to_owned());
        Intent::OpenTab(DockTab::Plugins)
    }

    /// What the panel was acted on since the last [`shown`].
    #[must_use]
    pub fn acted(&self) -> Vec<(String, Option<String>)> {
        self.painted.borrow().acted.clone()
    }

    /// The panel is `width` points wide, its text lines `line` high; `true`
    /// when that changed.
    #[must_use]
    pub fn measure(&self, width: f32, line: f32) -> bool {
        let size = &mut self.painted.borrow_mut().size;
        std::mem::replace(size, (width, line)) != (width, line)
    }
}

/// The panel for this frame, its tab `open` or not. What the last painting handed back is sent first.
pub fn shown<H: PanelHand + ?Sized>(host: &mut H, open: bool) -> Option<Shown> {
    let now = crate::metrics::instant_now();
    let painted = Rc::clone(&host.plugin_panel().painted);
    let (acted, size, choose) = {
        let mut painted = painted.borrow_mut();
        let acted = std::mem::take(&mut painted.acted);
        (acted, painted.size, painted.choose.take())
    };
    for (id, value) in acted {
        press(host, &id, value.as_deref());
    }
    let state = host.plugin_panel();
    if choose.is_some() {
        (state.chosen, state.refused, state.looked) = (choose, None, None);
    }
    if state.size != size {
        (state.size, state.looked) = (size, None);
    }
    let arrived = state.take_look();
    let opened = open && !std::mem::replace(&mut state.open, open);
    let due = (state.looked).is_none_or(|at| now.saturating_duration_since(at) >= LOOK);
    if due || opened {
        state.looked = Some(now);
        state.ask();
    }
    if arrived || due || opened {
        look(host, open);
    }
    let state = host.plugin_panel();
    let chosen = state.chosen.clone()?;
    let name = state.name_of(&chosen)?.to_owned();
    let unknown = &state.drawing.unknown;
    let unknown = (!unknown.is_empty()).then(|| format!("unknown shapes: {}", unknown.join(", ")));
    Some(Shown {
        buttons: model::strip(state.folders.clone()),
        chosen,
        said: state
            .said()
            .or(unknown)
            .map(|said| format!("{name}: {said}")),
        name,
        drawing: state.drawing.clone(),
        painted,
    })
}

/// Go by the last look at the folders, and with the tab open draw.
fn look<H: PanelHand + ?Sized>(host: &mut H, open: bool) {
    let state = host.plugin_panel();
    let Some(disk) = &state.disk else {
        return;
    };
    state.folders = (disk.screens.iter())
        .map(|(button, _)| button.clone())
        .collect();
    let manager = state.chosen.as_deref() == Some(model::MANAGER);
    let plugin = (disk.screens.iter())
        .find(|(button, _)| Some(&button.id) == state.chosen.as_ref())
        .or_else(|| disk.screens.first())
        .filter(|_| !manager);
    let id = plugin.map_or(model::MANAGER, |(button, _)| &button.id);
    let id = id.to_owned();
    state.chosen = Some(id.clone());
    if !open {
        return;
    }
    let files = plugin.map_or_else(
        || Ok(vec![("plugins.js".to_owned(), MANAGER_JS.to_owned())]),
        |(_, files)| files.clone(),
    );
    match files {
        Ok(files) => {
            state.load(&id, files);
            draw(host);
        }
        // Forgotten, so the next good read loads afresh.
        Err(why) => {
            (state.loaded, state.script) = (Default::default(), None);
            state.fault = Some(why);
            state.drawing = Drawing::default();
        }
    }
}

/// [`PanelHand::read`] off the last look: no folder or file is opened for it.
fn read<H: PanelHand + ?Sized>(host: &mut H, call: &str) -> HandResult {
    let panel = host.plugin_panel();
    if let Some(disk) = &panel.disk
        && call == LIST_CAPABILITY_ID
    {
        return Ok(disk.list.clone());
    }
    panel.reading = true;
    let answer = host.read(call);
    host.plugin_panel().reading = false;
    answer
}

impl PluginPanel {
    /// The script files as last read, while the panel makes a read of its own.
    pub(crate) fn files(&self) -> Option<&Files> {
        let disk = self.disk.as_ref().filter(|_| self.reading)?;
        disk.files.as_ref()
    }

    /// Look at the disk on a thread of its own, one look at a time. Nothing
    /// joins it, so it holds up no close.
    fn ask(&mut self) {
        if self.asked.is_some() {
            return;
        }
        let (send, found) = channel();
        let library = self.library;
        let work = move || drop(send.send(Disk::read(library)));
        // Refused, the last look stays and the next one is asked in a second.
        if crate::threads::spawn_detached("quantick-plugin-folders", work).is_ok() {
            self.asked = Some(found);
        }
    }

    /// Keep what the look under way found, if it is there; never waits.
    fn take_look(&mut self) -> bool {
        match self.asked.as_ref().map(Receiver::try_recv) {
            Some(Ok(disk)) => {
                (self.disk, self.asked) = (Some(disk), None);
                true
            }
            Some(Err(std::sync::mpsc::TryRecvError::Disconnected)) => {
                self.asked = None;
                false
            }
            _ => false,
        }
    }

    /// Run `files` as the screen of `id`, unless they already did.
    pub(crate) fn load(&mut self, id: &str, files: Vec<(String, String)>) {
        if self.loaded.0 == id && self.loaded.1 == files {
            return;
        }
        if self.loaded.0 != id {
            (self.memo, self.drawing) = (json!({}), Drawing::default());
        }
        (self.fault, self.refused, self.view) = (None, None, Value::Null);
        let texts: Vec<&str> = files.iter().map(|(_, text)| text.as_str()).collect();
        let source = format!("{PRELUDE}{}", texts.join("\n"));
        let loaded = panel_script_runtime().load(&source, PANEL_LIMITS);
        let script = loaded.map_err(|fault| self.fault = Some(said(&fault, &files)));
        self.script = script.ok();
        self.loaded = (id.to_owned(), files);
        let reads = self.call("__reads", &Value::Null);
        self.reads = reads
            .and_then(|reads| serde_json::from_value(reads).ok())
            .unwrap_or_default();
        self.reads.truncate(MAX_READS);
    }

    /// Why the screen is stopped or a press was refused.
    #[must_use]
    pub fn said(&self) -> Option<String> {
        self.fault.clone().or_else(|| self.refused.clone())
    }

    fn name_of(&self, id: &str) -> Option<&str> {
        if id == model::MANAGER {
            return Some("Plugins");
        }
        let found = self.folders.iter().find(|plugin| plugin.id == id);
        found.map(|plugin| plugin.name.as_str())
    }

    /// Call `hook` of the screen; a fault stops it.
    fn call(&mut self, hook: &str, input: &Value) -> Option<Value> {
        let answer = self.script.as_mut()?.call(hook, input, PANEL_LIMITS.fuel);
        answer
            .map_err(|fault| {
                self.fault = Some(said(&fault, &self.loaded.1));
                self.script = None;
            })
            .ok()
    }
}

/// `fault` of a screen made of `files`, at its file and line.
fn said(fault: &ScriptFault, files: &[(String, String)]) -> String {
    let lines = match fault {
        ScriptFault::Syntax { lines, .. } | ScriptFault::Thrown { lines, .. } => lines.as_slice(),
        _ => &[],
    };
    let Some(&(mut line)) = lines.first() else {
        return fault.to_string();
    };
    for (file, text) in files {
        let length = text.split('\n').count();
        if line <= length {
            return format!("{file} line {line}: {fault}");
        }
        line -= length;
    }
    fault.to_string()
}

/// Tell the screen what there is now, and draw it when that changed.
pub(crate) fn draw<H: PanelHand + ?Sized>(host: &mut H) {
    let reads = host.plugin_panel().reads.clone();
    let data: Map<String, Value> = reads
        .into_iter()
        .map(|call| {
            let answer = read(host, &call);
            let answer = answer.unwrap_or_else(|refused| json!({ "error": refused.message }));
            (call, answer)
        })
        .collect();
    let panel = host.plugin_panel();
    let (width, line) = panel.size;
    let view = json!({ "width": width, "unit": line, "memo": panel.memo, "data": data });
    if view == panel.view {
        return;
    }
    panel.view = view.clone();
    // A stopped screen keeps its last drawing.
    if let Some(answer) = panel.call("__drawer", &view) {
        panel.drawing = model::read(&answer, line);
    }
}

/// The user pressed the area `id`, or gave the field or list `id` the `value`.
pub fn press<H: PanelHand + ?Sized>(host: &mut H, id: &str, value: Option<&str>) {
    let state = host.plugin_panel();
    state.refused = None;
    let input = json!({ "id": id, "value": value, "view": state.view });
    let Some(mut answer) = state.call("__press", &input) else {
        return;
    };
    if !answer["memo"].is_null() {
        state.memo = answer["memo"].take();
    }
    let plugin = state.loaded.0.clone();
    // Read by key only: a press may answer anything.
    let steps = match answer.get_mut("do").map(Value::take).unwrap_or_default() {
        Value::Array(steps) => steps,
        Value::Null => Vec::new(),
        step => vec![step],
    };
    // Each once the one before it was taken, over the rows as they are then,
    // not as the screen was told them.
    let sent = steps.iter().try_for_each(|step| {
        let rows = rows(host)?;
        let call = model::press_call(&plugin, step, &rows)?;
        host.invoke(call)
            .map(drop)
            .map_err(|refused| ModelError::host(refused.message))
    });
    let state = host.plugin_panel();
    state.refused = sent.err().map(|refused| refused.to_string());
    // A switch changes the strip, so the folders are read again at once, and a
    // look begun before it is dropped.
    state.looked = (plugin != model::MANAGER).then(crate::metrics::instant_now);
    if plugin == model::MANAGER {
        state.asked = None;
    }
    draw(host);
}

/// Every watched row and its script.
fn rows<H: PanelHand + ?Sized>(host: &mut H) -> Result<Vec<(String, String)>, ModelError> {
    let answer = read(host, ANSWERS.id);
    let answer = answer.map_err(|refused| ModelError::host(refused.message))?;
    let rows = (answer["locks"].as_array())
        .ok_or_else(|| ModelError::host("the rows could not be read"))?;
    let text = |row: &Value, key: &str| row[key].as_str().unwrap_or_default().to_owned();
    Ok((rows.iter())
        .map(|row| (text(row, "row"), text(row, "script")))
        .collect())
}
