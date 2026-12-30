//! Plugins' screens over the window: each folder's drawer panel and price-axis
//! marks, and quantick's own screen that manages them, run on the lock scripts'
//! engine and limits, told what the calls it names answer, and the calls a
//! press sends.
//!
//! Contract: a screen is `screen({ reads, drawer, marks, press })`. A read is a
//! call whose descriptor says it changes nothing ([`may_read`]), made at most
//! once a second, after a press and when the active market or its position
//! changes. A press is the only thing that sends another call, once
//! `quantick_ui_model::plugin_panel` admits it. A fault stops that screen
//! alone, its marks with it, until its files change.
//! Owner: `quantick-shell-runtime`.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use quantick_control::registry::CapabilityDescriptor;
use quantick_control_handlers::lend::Lend;
use quantick_control_handlers::trade::Paper;
use quantick_control_wire::lock_script::ANSWERS;
use quantick_stores::plugins::{PluginRegistry, root};
use quantick_strategy::script_runtime::{Script, ScriptFault};
use quantick_ui_model::dock::Intent;
use quantick_ui_model::error::ModelError;
use quantick_ui_model::plugin_panel::{self as model, Drawing};
use quantick_ui_model::price_marks;
use quantick_workspace::dock::DockTab;
use serde_json::{Map, Value, json};

use crate::hand_calls::{Hand, HandResult};
use crate::scripts::{PANEL_LIMITS, panel_script_runtime};

/// How long the folders and what was read are trusted.
const LOOK: Duration = Duration::from_secs(1);
/// The most calls one screen reads.
const MAX_READS: usize = 8;
/// The most plugin folders whose marks are shown.
const MAX_SCREENS: usize = 8;

/// The plugin manager's screen.
const MANAGER_JS: &str = include_str!("plugin_manager.js");

/// What the screen is run behind, on the first line of the first file so that
/// every line keeps its number.
const PRELUDE: &str = "var __screen; function screen(s) { __screen = s; } \
     function __reads() { return __screen.reads || []; } \
     function __drawer(view) { return __screen.drawer(view); } \
     function __press(p) { return __screen.press(p.id, p.value, p.view); } \
     function __has_marks() { return typeof __screen.marks === 'function'; } \
     function __marks(view) { return __screen.marks(view); } ";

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

/// The panel between frames.
#[derive(Default)]
pub struct PluginPanel {
    /// The plugins with a screen.
    folders: Vec<model::Button>,
    /// One per plugin of `folders`, then the manager's.
    screens: Vec<Screen>,
    chosen: Option<String>,
    looked: Option<Instant>,
    /// Each read younger than `LOOK`: its drawing and what the screen was told.
    looks: Vec<(Instant, Drawing, Value)>,
    open: bool,
    dark: bool,
    /// The panel's width and line height, in points.
    size: (f32, f32),
    pub(crate) drawing: Drawing,
    refused: Option<String>,
    /// Every screen's marks, as the chart paints them.
    marks: Rc<Vec<Value>>,
    painted: Rc<RefCell<Painted>>,
}

/// One plugin's screen, loaded.
#[derive(Default)]
struct Screen {
    id: String,
    /// Its files by name and text.
    files: Vec<(String, String)>,
    /// `None` once a fault stopped it.
    script: Option<Box<dyn Script>>,
    reads: Vec<String>,
    has_marks: bool,
    memo: Value,
    /// What the drawer was last told.
    view: Value,
    /// What the marks were last told, and what they answered.
    told: Value,
    marks: Vec<Value>,
    fault: Option<String>,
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

/// The panel for this frame, its tab `open` or not, on a `dark` chart or not;
/// `None` before the first look. What the last painting handed back is
/// sent first, and the active tab is given the marks.
pub fn shown<H: PanelHand + Lend<Paper> + ?Sized>(
    host: &mut H,
    open: bool,
    dark: bool,
) -> Option<Shown> {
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
    let seen = Lend::<Paper>::lend(host).active_desk_mut().map(|desk| {
        let held = desk.account().venue().position();
        let held = held.map(|p| (p.side, p.quantity, p.avg_price));
        let orders = desk.working_orders().len();
        let symbol = desk.account().symbol().to_owned();
        let stamp = format!("{symbol} {held:?} {orders} {size:?} {dark}");
        let (_, kept, read, _) = desk.plugin_marks();
        let read = read.filter(|_| *kept == stamp);
        (symbol, stamp, read)
    });
    let state = host.plugin_panel();
    (state.size, state.dark) = (size, dark);
    if let Some(id) = choose {
        state.select(Some(id));
        (state.refused, state.looked) = (None, None);
    }
    let opened = !std::mem::replace(&mut state.open, open) && open;
    // Each tab's desk is read on its own clock: two windows take turns.
    let read = seen.as_ref().map_or(state.looked, |(.., read)| *read);
    // Each tab's kept read is drawn back unread; a press or another choice drops all.
    let looked = state.looked.is_some();
    (state.looks).retain(|(at, ..)| looked && now.saturating_duration_since(*at) < LOOK);
    let kept = (state.looks.iter()).find(|(at, ..)| Some(*at) == read && !opened);
    if let Some((_, drawing, view)) = kept.cloned() {
        (state.drawing, state.looked) = (drawing, read);
        if let Some(screen) = state.chosen_mut() {
            screen.view = view;
        }
    } else {
        state.looked = Some(now);
        look(host, open);
        let state = host.plugin_panel();
        let view = state.chosen_mut().map_or(Value::Null, |s| s.view.clone());
        state.looks.push((now, state.drawing.clone(), view));
        let marks = Rc::clone(&state.marks);
        let mut owner = Lend::<Paper>::lend(host);
        if let (Some((symbol, stamp, _)), Some(desk)) = (seen, owner.active_desk_mut()) {
            *desk.plugin_marks() = (symbol, stamp, Some(now), marks);
        }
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

/// Read the plugin folders again, ask each screen for its marks, and with the
/// tab open draw the chosen one.
fn look<H: PanelHand + ?Sized>(host: &mut H, open: bool) {
    let registry = root().map(PluginRegistry::discover).unwrap_or_default();
    let folders = registry.script_folders();
    let folders: Vec<_> = folders.filter(|p| !p.manifest.screen.is_empty()).collect();
    let state = host.plugin_panel();
    state.folders = (folders.iter())
        .map(|p| model::Button {
            id: p.manifest.id.clone(),
            name: p.manifest.name.clone(),
            glyph: model::glyph(&p.manifest.icon, p.manifest.chip),
            more: Vec::new(),
        })
        .collect();
    // The manager last: chosen where no plugin has a screen.
    let ids = folders.iter().map(|p| p.manifest.id.as_str());
    let mut was = std::mem::take(&mut state.screens);
    state.screens = (ids.chain([model::MANAGER]))
        .map(|id| {
            let found = was.iter().position(|s| s.id == id);
            let mut screen = found.map(|at| was.swap_remove(at)).unwrap_or_default();
            id.clone_into(&mut screen.id);
            screen
        })
        .collect();
    let manager = || Ok(vec![("plugins.js".to_owned(), MANAGER_JS.to_owned())]);
    let files =
        (folders.iter().map(|plugin| plugin.screen_files())).chain(std::iter::once_with(manager));
    for (screen, files) in state.screens.iter_mut().zip(files) {
        match files {
            Ok(files) => screen.load(files),
            // Forgotten, so the next good read loads afresh.
            Err(why) => {
                if state.chosen.as_ref() == Some(&screen.id) {
                    state.drawing = Drawing::default();
                }
                *screen = Screen {
                    id: std::mem::take(&mut screen.id),
                    fault: Some(why.to_string()),
                    ..Screen::default()
                };
            }
        }
    }
    state.choose();
    mark(host);
    if open {
        draw(host);
    }
}

impl Screen {
    /// Run `files`, unless they already do.
    fn load(&mut self, files: Vec<(String, String)>) {
        if self.files == files {
            return;
        }
        (self.fault, self.view, self.told) = (None, Value::Null, Value::Null);
        self.marks.clear();
        if self.memo.is_null() {
            self.memo = json!({});
        }
        let texts: Vec<&str> = files.iter().map(|(_, text)| text.as_str()).collect();
        let source = format!("{PRELUDE}{}", texts.join("\n"));
        let loaded = panel_script_runtime().load(&source, PANEL_LIMITS);
        let script = loaded.map_err(|fault| self.fault = Some(said(&fault, &files)));
        self.script = script.ok();
        self.files = files;
        let reads = self.call("__reads", &Value::Null);
        self.reads = reads
            .and_then(|reads| serde_json::from_value(reads).ok())
            .unwrap_or_default();
        self.reads.truncate(MAX_READS);
        let has_marks = self.call("__has_marks", &Value::Null);
        self.has_marks = has_marks.is_some_and(|has| has == Value::Bool(true));
    }

    /// Call `hook` of the screen; a fault stops it and takes its marks.
    fn call(&mut self, hook: &str, input: &Value) -> Option<Value> {
        let answer = self.script.as_mut()?.call(hook, input, PANEL_LIMITS.fuel);
        answer
            .map_err(|fault| {
                self.fault = Some(said(&fault, &self.files));
                self.script = None;
                self.marks.clear();
            })
            .ok()
    }
}

impl PluginPanel {
    /// Draw `id` from here on.
    fn select(&mut self, id: Option<String>) {
        if self.chosen != id {
            (self.chosen, self.drawing) = (id, Drawing::default());
            self.screens.iter_mut().for_each(|s| s.view = Value::Null);
        }
    }

    /// The chosen screen, else the first.
    fn choose(&mut self) {
        let kept = (self.screens.iter()).find(|s| Some(&s.id) == self.chosen.as_ref());
        let next = kept.or_else(|| self.screens.first()).map(|s| s.id.clone());
        self.select(next);
    }

    fn chosen_mut(&mut self) -> Option<&mut Screen> {
        let chosen = self.chosen.as_deref()?;
        self.screens.iter_mut().find(|s| s.id == chosen)
    }

    /// Why the chosen screen is stopped or a press was refused.
    #[must_use]
    pub fn said(&self) -> Option<String> {
        let chosen = self
            .screens
            .iter()
            .find(|s| Some(&s.id) == self.chosen.as_ref());
        let fault = chosen.and_then(|s| s.fault.clone());
        fault.or_else(|| self.refused.clone())
    }

    fn name_of(&self, id: &str) -> Option<&str> {
        if id == model::MANAGER {
            return Some("Plugins");
        }
        let found = self.folders.iter().find(|plugin| plugin.id == id);
        found.map(|plugin| plugin.name.as_str())
    }
}

/// What each call of `reads` answers, by its name.
fn answers<H: PanelHand + ?Sized>(host: &mut H, reads: Vec<String>) -> Map<String, Value> {
    reads
        .into_iter()
        .map(|call| {
            let answer = host.read(&call);
            let answer = answer.unwrap_or_else(|refused| json!({ "error": refused.message }));
            (call, answer)
        })
        .collect()
}

/// Ask each screen with marks for them, when what it would be told has changed.
fn mark<H: PanelHand + ?Sized>(host: &mut H) {
    let screens = host.plugin_panel().screens.iter().enumerate();
    let marking = screens.filter(|(_, screen)| screen.has_marks);
    let marking: Vec<usize> = marking.map(|(at, _)| at).take(MAX_SCREENS).collect();
    for &at in &marking {
        let screen = &host.plugin_panel().screens[at];
        if screen.script.is_none() {
            continue;
        }
        let reads = screen.reads.clone();
        let data = answers(host, reads);
        let panel = host.plugin_panel();
        let dark = panel.dark;
        let screen = &mut panel.screens[at];
        let view = json!({ "dark": dark, "memo": screen.memo, "data": data });
        if view == screen.told {
            continue;
        }
        screen.told.clone_from(&view);
        if let Some(answer) = screen.call("__marks", &view) {
            screen.marks = price_marks::read(&answer);
        }
    }
    let panel = host.plugin_panel();
    let marks = marking.iter().flat_map(|&at| &panel.screens[at].marks);
    let marks: Vec<Value> = marks.cloned().collect();
    if *panel.marks != marks {
        panel.marks = Rc::new(marks);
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

/// Tell the chosen screen what there is now, and draw it when that changed.
pub(crate) fn draw<H: PanelHand + ?Sized>(host: &mut H) {
    let Some(screen) = host.plugin_panel().chosen_mut() else {
        return;
    };
    let reads = screen.reads.clone();
    let data = answers(host, reads);
    let panel = host.plugin_panel();
    let ((width, line), dark) = (panel.size, panel.dark);
    let Some(screen) = panel.chosen_mut() else {
        return;
    };
    let view = json!({ "width": width, "unit": line, "dark": dark,
        "memo": screen.memo, "data": data });
    if view == screen.view {
        return;
    }
    screen.view.clone_from(&view);
    // A stopped screen keeps its last drawing.
    if let Some(answer) = screen.call("__drawer", &view) {
        panel.drawing = model::read(&answer, line);
    }
}

/// The user pressed the area `id`, or gave the field or list `id` the `value`.
pub fn press<H: PanelHand + ?Sized>(host: &mut H, id: &str, value: Option<&str>) {
    let state = host.plugin_panel();
    state.refused = None;
    let Some(screen) = state.chosen_mut() else {
        return;
    };
    let input = json!({ "id": id, "value": value, "view": screen.view });
    let Some(mut answer) = screen.call("__press", &input) else {
        return;
    };
    if !answer["memo"].is_null() {
        screen.memo = answer["memo"].take();
    }
    let plugin = screen.id.clone();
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
    // The marks and, after a switch, the strip follow on this frame.
    state.looked = None;
    draw(host);
}

/// Every watched row and its script.
fn rows<H: PanelHand + ?Sized>(host: &mut H) -> Result<Vec<(String, String)>, ModelError> {
    let answer = host.read(ANSWERS.id);
    let answer = answer.map_err(|refused| ModelError::host(refused.message))?;
    let rows = (answer["locks"].as_array())
        .ok_or_else(|| ModelError::host("the rows could not be read"))?;
    let text = |row: &Value, key: &str| row[key].as_str().unwrap_or_default().to_owned();
    Ok((rows.iter())
        .map(|row| (text(row, "row"), text(row, "script")))
        .collect())
}

#[cfg(test)]
#[path = "plugin_panel_load_tests.rs"]
mod load_tests;
