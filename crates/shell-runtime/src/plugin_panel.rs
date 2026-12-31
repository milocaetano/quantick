//! Plugins' screens: each folder's drawer panel, price-axis marks and top bar
//! lamp, and quantick's own that manages them, run on the lock scripts' engine and limits,
//! told what the calls it names answer, and the calls a press sends.
//!
//! Contract: a screen is `screen({ reads, drawer, marks, lamp, press })`. A read is a
//! call whose descriptor says it changes nothing ([`may_read`]), made at most
//! once a second, after a press, when the folders are read again and when the
//! active market or its position changes. A press is the only thing that sends
//! another call, once `quantick_ui_model::plugin_panel` admits it. A fault
//! stops that screen alone, its marks with it and its lamp saying so, until its
//! files change.
//! No folder or file is read on the window's thread: a thread of its own reads
//! them ([`Folders`]) and the panel goes by the last read it finished.
//! Owner: `quantick-shell-runtime`.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use quantick_control::registry::CapabilityDescriptor;
use quantick_control_handlers::lend::Lend;
use quantick_control_handlers::lock_script::Files;
use quantick_control_handlers::plugin_list::{Folders, Shelf};
use quantick_control_handlers::trade::Paper;
use quantick_control_wire::lock_script::ANSWERS;
use quantick_strategy::script_runtime::{Script, ScriptFault};
use quantick_ui_model::dock::Intent;
use quantick_ui_model::error::ModelError;
use quantick_ui_model::lamps::ScriptLamp;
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
/// The most plugin folders whose marks and lamps are shown.
const MAX_SCREENS: usize = 8;

/// The plugin manager's screen.
const MANAGER_JS: &str = include_str!("plugin_manager.js");

/// What the screen is run behind, on the first line of the first file so that
/// every line keeps its number.
const PRELUDE: &str = "var __screen; function screen(s) { __screen = s; } \
     function __reads() { return __screen.reads || []; } \
     function __drawer(view) { return __screen.drawer(view); } \
     function __press(p) { return __screen.press(p.id, p.value, p.view); } \
     function __has(name) { return typeof __screen[name] === 'function'; } \
     function __marks(view) { return __screen.marks(view); } \
     function __lamp(view) { return __screen.lamp(view) || null; } ";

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
    /// When the folders were last asked for.
    asked: Option<Instant>,
    /// `None` drops every kept read.
    looked: Option<Instant>,
    /// Each read younger than `LOOK`: its drawing and what the screen was told.
    looks: Vec<(Instant, Drawing, Value)>,
    /// The strategy library's folder; `None`: the default.
    library: Option<&'static str>,
    /// What the folders held when last read.
    pub(crate) shelf: Shelf,
    open: bool,
    dark: bool,
    /// The asset of the chart in view, as the locks name it.
    asset: Option<String>,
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
    has_lamp: bool,
    /// Its files ran at least once, so `has_lamp` is what they declare.
    ran: bool,
    /// What the lamp last answered, by the asset it was told.
    lamps: BTreeMap<Option<String>, Value>,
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
        choose(&self.painted, &self.chosen, id, open)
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

/// The press of the button of the plugin `id`, `chosen`'s panel `open` or not.
fn choose(painted: &RefCell<Painted>, chosen: &str, id: &str, open: bool) -> Intent {
    if open && id == chosen {
        return Intent::Select(DockTab::Plugins);
    }
    painted.borrow_mut().choose = Some(id.to_owned());
    Intent::OpenTab(DockTab::Plugins)
}

/// The panel for this frame, its tab `open` or not, on a `dark` chart or not;
/// `None` before the first read of the folders. What the last painting handed
/// back is sent first, and the active tab is given the marks.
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
    let clicked = Lend::<Paper>::lend(host)
        .active_desk_mut()
        .map(|desk| desk.take_mark_clicks());
    for click in clicked.unwrap_or_default() {
        send(host, Some(&click.screen), &click.press, None);
    }
    let state = host.plugin_panel();
    let opened = !std::mem::replace(&mut state.open, open) && open;
    // A new read of the folders refreshes every screen.
    if state.take_look() {
        state.looked = None;
    }
    // One clock for the app, whichever tab or window draws.
    if opened || (state.asked).is_none_or(|at| now.saturating_duration_since(at) >= LOOK) {
        state.asked = Some(now);
        state.ask();
    }
    let seen = Lend::<Paper>::lend(host).active_desk_mut().map(|desk| {
        let held = desk.account().venue().position();
        let held = held.map(|p| (p.side, p.quantity, p.avg_price));
        let orders = desk.working_orders().len();
        let symbol = desk.account().symbol().to_owned();
        let asset = desk.account().lock_at().asset.to_owned();
        let stamp = format!("{symbol} {asset} {held:?} {orders} {size:?} {dark}");
        let (_, kept, read, _) = desk.plugin_marks();
        let read = read.filter(|_| *kept == stamp);
        let asset = Some(asset).filter(|asset| !asset.is_empty());
        (symbol, stamp, read, asset)
    });
    let state = host.plugin_panel();
    (state.size, state.dark) = (size, dark);
    state.asset = seen.as_ref().and_then(|(.., asset)| asset.clone());
    if let Some(id) = choose {
        state.select(Some(id));
        state.looked = None;
    }
    // Each tab's desk is read on its own clock: two windows take turns.
    let read = seen.as_ref().map_or(state.looked, |(_, _, read, _)| *read);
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
        if let (Some((symbol, stamp, ..)), Some(desk)) = (seen, owner.active_desk_mut()) {
            *desk.plugin_marks() = (symbol, stamp, Some(now), marks);
        }
    }
    let state = host.plugin_panel();
    let chosen = state.chosen.clone()?;
    // Chosen and no plugin's: the manager.
    let found = state.folders.iter().find(|plugin| plugin.id == chosen);
    let name = found.map_or("Plugins", |plugin| &plugin.name).to_owned();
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

/// Take up the screens of the last read of the folders, ask each for its marks,
/// and with the tab open draw the chosen one. Nothing before the first read.
fn look<H: PanelHand + ?Sized>(host: &mut H, open: bool) {
    let state = host.plugin_panel();
    let Some(found) = &state.shelf.found else {
        return;
    };
    let folders = found.plugins.script_folders();
    let folders: Vec<_> = folders.filter(|p| !p.manifest.screen.is_empty()).collect();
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
    let files = folders.iter().map(|plugin| {
        let files = found.screens.get(&plugin.manifest.id).cloned();
        files.unwrap_or_else(|| Ok(Vec::new()))
    });
    let files = files.chain(std::iter::once_with(manager));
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
                    has_lamp: screen.has_lamp,
                    ran: screen.ran,
                    ..Screen::default()
                };
            }
        }
    }
    state.select(state.chosen.clone());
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
        self.lamps.clear();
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
        self.has_marks = self.has("marks");
        let has_lamp = self.has("lamp");
        if self.script.is_some() {
            (self.has_lamp, self.ran) = (has_lamp, true);
        } else if !self.ran {
            // Never ran: only its text can say it meant to light one.
            self.has_lamp = self.files.iter().any(|(_, text)| text.contains("lamp("));
        }
    }

    /// Whether the screen has the function `name`.
    fn has(&mut self, name: &str) -> bool {
        let has = self.call("__has", &Value::from(name));
        has == Some(Value::Bool(true))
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
    /// A panel whose script library is in `library` (`None`: the default).
    pub(crate) fn over(library: Option<&'static str>) -> Self {
        Self {
            library,
            ..Self::default()
        }
    }

    /// The script files as last read.
    pub(crate) fn files(&self) -> Option<&Files> {
        self.shelf.found.as_ref().map(|found| &found.files)
    }

    /// Read the folders on a thread of its own, one read at a time. Nothing
    /// joins it, so it holds up no close.
    fn ask(&mut self) {
        if self.shelf.asked.is_some() {
            return;
        }
        let (send, found) = channel();
        let library = self.library;
        let work = move || drop(send.send(Folders::read(library)));
        // Refused, the last read stays and the next is asked in a second.
        if crate::threads::spawn_detached("quantick-plugin-folders", work).is_ok() {
            self.shelf.asked = Some(found);
        }
    }

    /// Keep what the read under way found, if it is there; never waits.
    fn take_look(&mut self) -> bool {
        let answer = match self.shelf.asked.as_ref().map(Receiver::try_recv) {
            None | Some(Err(TryRecvError::Empty)) => return false,
            Some(answer) => answer,
        };
        self.shelf.asked = None;
        let found = answer.map(|found| self.shelf.found = Some(found));
        found.is_ok()
    }

    /// Draw `wanted` from here on, else the first screen.
    fn select(&mut self, wanted: Option<String>) {
        let known = self.screens.iter().any(|s| Some(&s.id) == wanted.as_ref());
        let first = self.screens.first().map(|s| s.id.clone());
        let next = if known { wanted } else { first };
        if self.chosen != next {
            (self.chosen, self.drawing, self.refused) = (next, Drawing::default(), None);
            self.screens.iter_mut().for_each(|s| s.view = Value::Null);
        }
    }

    fn chosen_mut(&mut self) -> Option<&mut Screen> {
        let chosen = self.chosen.as_deref()?;
        self.screens.iter_mut().find(|s| s.id == chosen)
    }

    /// The screens' lamps on a chart of `asset`, empty for none: what each
    /// answered when told it, never another's.
    #[must_use]
    pub fn lamps(&self, asset: &str) -> Vec<ScriptLamp> {
        let asset = (!asset.is_empty()).then(|| asset.to_owned());
        let lit = self.screens.iter().filter(|screen| screen.has_lamp);
        lit.filter_map(|screen| {
            let plugin = self.folders.iter().find(|p| p.id == screen.id)?;
            let answer = match &screen.fault {
                Some(fault) => Err(fault.as_str()),
                None => Ok(screen.lamps.get(&asset)?),
            };
            ScriptLamp::read(plugin, answer)
        })
        .collect()
    }

    /// The lamp of the plugin `id` was pressed: its strip button's press, the
    /// dock `visible` on `tab`.
    #[must_use]
    pub fn press_lamp(&mut self, id: &str, visible: bool, tab: Option<DockTab>) -> Intent {
        let chosen = self.chosen.as_deref().unwrap_or_default();
        let open = visible && tab == Some(DockTab::Plugins);
        choose(&self.painted, chosen, id, open)
    }

    /// Why the chosen screen is stopped or a press was refused.
    #[must_use]
    pub fn said(&self) -> Option<String> {
        let mut screens = self.screens.iter();
        let chosen = screens.find(|s| Some(&s.id) == self.chosen.as_ref());
        let fault = chosen.and_then(|s| s.fault.clone());
        fault.or_else(|| self.refused.clone())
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

/// Ask each screen with marks or a lamp for them, when what it would be told
/// has changed.
pub(crate) fn mark<H: PanelHand + ?Sized>(host: &mut H) {
    let screens = &host.plugin_panel().screens;
    let marking = (0..screens.len()).filter(|&at| screens[at].has_marks || screens[at].has_lamp);
    let marking: Vec<usize> = marking.take(MAX_SCREENS).collect();
    for &at in &marking {
        let screen = &host.plugin_panel().screens[at];
        if screen.script.is_none() {
            continue;
        }
        let reads = screen.reads.clone();
        let data = answers(host, reads);
        let panel = host.plugin_panel();
        let (dark, asset) = (panel.dark, panel.asset.clone());
        let screen = &mut panel.screens[at];
        let view = json!({ "dark": dark, "asset": asset, "memo": screen.memo, "data": data });
        if view == screen.told {
            continue;
        }
        screen.told.clone_from(&view);
        if screen.has_marks
            && let Some(answer) = screen.call("__marks", &view)
        {
            screen.marks = price_marks::read(&answer, &screen.id);
        }
        if screen.has_lamp
            && let Some(answer) = screen.call("__lamp", &view)
        {
            screen.lamps.insert(asset, answer);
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
    let ((width, line), dark, asset) = (panel.size, panel.dark, panel.asset.clone());
    let Some(screen) = panel.chosen_mut() else {
        return;
    };
    let view = json!({ "width": width, "unit": line, "dark": dark,
        "asset": asset, "memo": screen.memo, "data": data });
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
    send(host, None, id, value);
}

/// [`press`], or with `marked` a click on that screen's mark, told its marks' view.
fn send<H: PanelHand + ?Sized>(host: &mut H, marked: Option<&str>, id: &str, value: Option<&str>) {
    let state = host.plugin_panel();
    state.refused = None;
    let screen = match marked {
        Some(by) => state.screens.iter_mut().find(|s| s.id == by),
        None => state.chosen_mut(),
    };
    let Some(screen) = screen else {
        return;
    };
    let view = marked.map_or(&screen.view, |_| &screen.told);
    let input = json!({ "id": id, "value": value, "view": view });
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
    // The marks and, after a switch, the strip follow on this frame, and the
    // manager has the folders read again at once.
    state.looked = None;
    if plugin == model::MANAGER {
        state.asked = None;
    }
    // A mark's screen may be closed: the next look draws what is open.
    if marked.is_none() {
        draw(host);
    }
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
