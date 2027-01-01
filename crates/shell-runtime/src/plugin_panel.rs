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
//! No frame waits for a script: each screen runs on a thread of its own
//! ([`screen`]), the panel paints its last answer, and an answer it owes for
//! too long is said, never shown as current.
//! No folder or file is read on the window's thread: a thread of its own reads
//! them ([`Folders`]) and the panel goes by the last read it finished.
//! Owner: `quantick-shell-runtime`.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use quantick_control::registry::CapabilityDescriptor;
use quantick_control_handlers::TabDirectory;
use quantick_control_handlers::lend::Lend;
use quantick_control_handlers::lock_script::Files;
use quantick_control_handlers::plugin_list::settings::FormSlot;
use quantick_control_handlers::plugin_list::{Folders, Shelf};
use quantick_control_handlers::trade::Paper;
use quantick_control_wire::lock_script::ANSWERS;
use quantick_strategy::script_runtime::ScriptRuntime;
use quantick_ui_model::dock::Intent;
use quantick_ui_model::error::ModelError;
use quantick_ui_model::lamps::ScriptLamp;
use quantick_ui_model::plugin_panel::{self as model, Drawing};
use quantick_ui_model::plugin_settings_form::SettingsForm;
use quantick_workspace::dock::DockTab;
use serde_json::{Map, Value, json};

use crate::hand_calls::{Hand, HandResult};
use crate::scripts::panel_script_runtime;

mod form;
mod screen;
use screen::{Chart, Heard, Market, Press, Question, Screen, Trust};

/// How long the folders and what was read are trusted.
const LOOK: Duration = Duration::from_secs(1);
/// What is said of a screen that owes an answer, with and without one to show.
const OLD: &str = "no answer yet; this is what it drew before";
const NO_ANSWER: &str = "no answer yet";
/// What is said of a press its screen never got.
const CHANGED: &str = "the screen changed before the press ran; press again";
/// The longest a press's calls wait for a frame of its own tab.
const ELSEWHERE: Duration = Duration::from_secs(1);
const MOVED: &str = "the chart changed before the press was sent; press again";
/// The most plugin folders whose marks and lamps are shown.
const MAX_SCREENS: usize = 8;

/// The plugin manager's screen.
const MANAGER_JS: &str = include_str!("plugin_manager.js");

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
pub trait PanelHand: Hand + TabDirectory {
    fn plugin_panel(&mut self) -> &mut PluginPanel;

    /// Run `call`, without input, if [`may_read`] admits it: no journal row
    /// and no replay trace.
    ///
    /// # Errors
    /// It may not be read, or the call's own refusal.
    fn read(&mut self, call: &str) -> HandResult;
}

/// The calls a press answered with, until a frame of its tab sends them.
struct Waiting {
    plugin: String,
    steps: Vec<Value>,
    /// Kept once every call is taken.
    memo: Value,
    chart: Chart,
    since: Instant,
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
    /// Counted up to have every tab's desk read again.
    round: u64,
    /// What was last read where no desk keeps it.
    bare: (String, Option<Instant>),
    /// The strategy library's folder; `None`: the default.
    library: Option<&'static str>,
    /// Keeps a test's read of the folders unanswered.
    #[cfg(test)]
    held: Option<std::sync::mpsc::Sender<Folders>>,
    /// Whose settings form is wanted, and the one that is open.
    pub(crate) slot: FormSlot,
    form: Option<Rc<RefCell<SettingsForm>>>,
    /// What the folders held when last read.
    pub(crate) shelf: Shelf,
    open: bool,
    dark: bool,
    /// The market of the chart in view.
    market: Market,
    chart: Chart,
    waiting: Vec<Waiting>,
    /// The panel's width and line height, in points.
    size: (f32, f32),
    refused: Option<String>,
    /// The marks the chart in view was last given.
    marks: Rc<Vec<Value>>,
    painted: Rc<RefCell<Painted>>,
    /// The engine screens run on; `None`: [`panel_script_runtime`].
    engine: Option<&'static dyn ScriptRuntime>,
}

/// What a painting showed, which a press made on it is told.
#[derive(Default)]
struct Seen {
    screen: String,
    chart: Chart,
    view: Value,
}

/// What the painted panel hands back for the next frame.
#[derive(Default)]
struct Painted {
    /// Each area acted on, with a field's or a list's new value and what was
    /// on screen then.
    acted: Vec<(String, Option<String>, Rc<Seen>)>,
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
    /// A fault of the screen, an answer it owes, a refused press or shapes
    /// left out.
    pub said: Option<String>,
    /// A settings form, painted in place of the drawing.
    pub form: Option<Rc<RefCell<SettingsForm>>>,
    /// The drawer is to be opened on this panel.
    pub raise: bool,
    seen: Rc<Seen>,
    painted: Rc<RefCell<Painted>>,
}

impl Shown {
    /// The user pressed the area `id`, or gave it `value`.
    pub fn act(&self, id: &str, value: Option<String>) {
        let acted = (id.to_owned(), value, Rc::clone(&self.seen));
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
        let painted = self.painted.borrow();
        let acted = painted.acted.iter();
        acted
            .map(|(id, value, _)| (id.clone(), value.clone()))
            .collect()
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
/// back is queued for its screen, the answers that are in are kept, and the
/// active tab is given the marks. No script is waited for.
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
    let tab = host.tab_id_at(host.active_tab_index());
    let on = Lend::<Paper>::lend(host).active_desk_mut().map(|desk| {
        let account = desk.account();
        format!("{} {:?}", account.symbol(), account.lock_at().route)
    });
    host.plugin_panel().chart = (tab, on.unwrap_or_default());
    let clicked = Lend::<Paper>::lend(host).active_desk_mut().map(|desk| {
        let asset = desk.account().lock_at().asset.to_owned();
        let market = (desk.account().symbol().to_owned(), asset);
        (market, desk.take_mark_clicks())
    });
    let state = host.plugin_panel();
    // A new press takes the last refusal with it.
    if !acted.is_empty() || clicked.as_ref().is_some_and(|(_, all)| !all.is_empty()) {
        state.refused = None;
    }
    for (id, value, seen) in acted {
        let press = Press {
            id,
            value,
            view: seen.view.clone(),
            chart: seen.chart.clone(),
        };
        state.queue(&seen.screen, press);
    }
    if let Some((market, clicks)) = clicked {
        for click in clicks {
            let screen = state.screens.iter().find(|s| s.id == click.screen);
            let kept = screen.and_then(|s| s.kept.get(&market));
            let view = kept.map_or(Value::Null, |kept| kept.view.clone());
            let press = Press {
                id: click.press,
                value: None,
                view,
                chart: state.chart.clone(),
            };
            state.queue(&click.screen, press);
        }
    }
    heard(host);
    let state = host.plugin_panel();
    let opened = !std::mem::replace(&mut state.open, open) && open;
    // A new read of the folders refreshes every screen.
    if state.take_look() {
        state.round += 1;
    }
    // One clock for the app, whichever tab or window draws.
    if opened || (state.asked).is_none_or(|at| now.saturating_duration_since(at) >= LOOK) {
        state.asked = Some(now);
        state.ask();
    }
    if let Some(id) = choose {
        if id != model::MANAGER {
            state.slot.open = None;
        }
        state.select(Some(id));
        state.round += 1;
    }
    form::settle(host, open);
    let state = host.plugin_panel();
    let round = state.round;
    // Each tab's desk is read on its own clock: two windows take turns.
    let seen = Lend::<Paper>::lend(host).active_desk_mut().map(|desk| {
        let held = desk.account().venue().position();
        let held = held.map(|p| (p.side, p.quantity, p.avg_price));
        let orders = desk.working_orders().len();
        let symbol = desk.account().symbol().to_owned();
        let asset = desk.account().lock_at().asset.to_owned();
        let stamp = format!("{symbol} {asset} {held:?} {orders} {size:?} {dark} {round}");
        let (_, kept, read, _) = desk.plugin_marks();
        let read = read.filter(|_| *kept == stamp);
        ((symbol, asset), stamp, read)
    });
    let state = host.plugin_panel();
    (state.size, state.dark) = (size, dark);
    let desk = seen.is_some();
    let (market, stamp, read) = seen.unwrap_or_else(|| {
        let stamp = format!("{size:?} {dark} {round}");
        let read = state.bare.1.filter(|_| state.bare.0 == stamp);
        (Market::default(), stamp, read)
    });
    state.market = market;
    let due = opened || read.is_none_or(|at| now.saturating_duration_since(at) >= LOOK);
    if due {
        look(host, open);
        if !desk {
            host.plugin_panel().bare = (stamp, Some(now));
        } else if let Some(desk) = Lend::<Paper>::lend(host).active_desk_mut() {
            let (_, kept, read, _) = desk.plugin_marks();
            (*kept, *read) = (stamp, Some(now));
        }
    }
    let state = host.plugin_panel();
    state.send(now);
    let marks = state.marks_now(now);
    let symbol = state.market.0.clone();
    if let Some(desk) = Lend::<Paper>::lend(host).active_desk_mut() {
        let (of, _, _, kept) = desk.plugin_marks();
        if *of != symbol || !Rc::ptr_eq(kept, &marks) {
            (*of, *kept) = (symbol, marks);
        }
    }
    host.plugin_panel().panel(painted, now)
}

/// Keep every answer that is in, and send the calls presses asked for.
fn heard<H: PanelHand + ?Sized>(host: &mut H) {
    let now = crate::metrics::instant_now();
    let state = host.plugin_panel();
    let mut pressed = Vec::new();
    for screen in &mut state.screens {
        match screen.hear() {
            Heard::Nothing => {}
            Heard::Loaded => state.round += 1,
            Heard::Pressed { answer, chart } => {
                pressed.push((screen.id.clone(), answer, chart));
            }
        }
    }
    for (plugin, answer, chart) in pressed {
        state.answered(plugin, answer, chart, now);
    }
    // Each window shows one chart: a press waits for a frame of its own tab.
    let tab = state.chart.0;
    let (due, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut state.waiting)
        .into_iter()
        .partition(|press| {
            press.chart.0 == tab || now.saturating_duration_since(press.since) >= ELSEWHERE
        });
    state.waiting = waiting;
    for press in due {
        send_calls(host, press);
    }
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
            Ok(files) => {
                if screen.load(files) {
                    state.refused = Some(CHANGED.to_owned());
                }
            }
            // Forgotten, so the next good read loads afresh.
            Err(why) => {
                let id = std::mem::take(&mut screen.id);
                *screen = Screen::stopped(id, why.to_string(), screen.has_lamp, screen.ran);
            }
        }
    }
    state.select(state.chosen.clone());
    mark(host);
    if open {
        draw(host);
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
            (self.chosen, self.refused) = (next, None);
        }
    }

    fn chosen(&self) -> Option<&Screen> {
        let chosen = self.chosen.as_deref()?;
        self.screens.iter().find(|s| s.id == chosen)
    }

    /// Queue `press` for the screen `screen`.
    fn queue(&mut self, screen: &str, press: Press) {
        let found = self.screens.iter_mut().find(|s| s.id == screen);
        let Some(screen) = found else {
            self.refused = Some(CHANGED.to_owned());
            return;
        };
        // A stopped screen's own words already say why.
        if !screen.press(press) && screen.fault.is_none() {
            self.refused = Some("too many presses wait for this screen".to_owned());
        }
    }

    /// Take up a press's answer: its calls wait to be sent, and its memo with
    /// them; a memo with no calls is kept at once.
    fn answered(&mut self, plugin: String, mut answer: Value, chart: Chart, since: Instant) {
        self.round += 1;
        let memo = answer.get_mut("memo").map(Value::take).unwrap_or_default();
        // Read by key only: a press may answer anything.
        let steps = match answer.get_mut("do").map(Value::take).unwrap_or_default() {
            Value::Array(steps) => steps,
            Value::Null => Vec::new(),
            step => vec![step],
        };
        if steps.is_empty() {
            self.remember(&plugin, memo);
            return;
        }
        self.waiting.push(Waiting {
            plugin,
            steps,
            memo,
            chart,
            since,
        });
    }

    /// The screen `plugin` is told `memo` from here on, unless it is null.
    fn remember(&mut self, plugin: &str, memo: Value) {
        let screen = self.screens.iter_mut().find(|s| s.id == plugin);
        if let Some(screen) = screen
            && !memo.is_null()
        {
            screen.memo = memo;
        }
    }

    /// Hand each screen that owes no answer its next question.
    fn send(&mut self, now: Instant) {
        let engine = self.engine.unwrap_or_else(panel_script_runtime);
        for screen in &mut self.screens {
            screen.ask_next(engine, now);
        }
    }

    /// The screens with marks or a lamp that are shown.
    fn marking(&self) -> impl Iterator<Item = usize> {
        let marking = |s: &Screen| s.has_marks || s.has_lamp;
        let screens = self.screens.iter().enumerate();
        let marking = screens.filter(move |(_, s)| marking(s)).map(|(at, _)| at);
        marking.take(MAX_SCREENS)
    }

    /// The marks of the market in view that may be shown now, the same list
    /// while they do not change.
    fn marks_now(&mut self, now: Instant) -> Rc<Vec<Value>> {
        let kept = self.marking().filter_map(|at| {
            let screen = &self.screens[at];
            let kept = screen.kept.get(&self.market)?;
            (screen.trust(kept.at, now) == Trust::Fresh).then_some(&kept.marks)
        });
        let marks: Vec<&Value> = kept.flatten().collect();
        if !self.marks.iter().eq(marks.iter().copied()) {
            self.marks = Rc::new(marks.into_iter().cloned().collect());
        }
        Rc::clone(&self.marks)
    }

    /// What this frame paints of the chosen screen.
    fn panel(&mut self, painted: Rc<RefCell<Painted>>, now: Instant) -> Option<Shown> {
        let chosen = self.chosen.clone()?;
        // Chosen and no plugin's: the manager.
        let found = self.folders.iter().find(|plugin| plugin.id == chosen);
        let name = found.map_or("Plugins", |plugin| &plugin.name).to_owned();
        let screen = self.chosen();
        let drawn = screen.and_then(|s| {
            let drawn = s.drawn.get(&self.market)?;
            let shows = s.fault.is_some() || s.trust(drawn.at, now) != Trust::Gone;
            shows.then_some(drawn)
        });
        let fault = screen.and_then(|s| s.fault.clone());
        let late = screen.is_some_and(|s| s.late(now));
        let waiting = if drawn.is_some() { OLD } else { NO_ANSWER };
        let drawing = match drawn {
            Some(drawn) => drawn.drawing.clone(),
            None if fault.is_some() => Drawing::default(),
            None => loading(self.size),
        };
        let unknown = &drawing.unknown;
        let unknown =
            (!unknown.is_empty()).then(|| format!("unknown shapes: {}", unknown.join(", ")));
        let said = fault
            .or_else(|| late.then(|| waiting.to_owned()))
            .or_else(|| self.refused.clone())
            .or(unknown);
        let view = drawn.map_or(Value::Null, |drawn| drawn.view.clone());
        let form = self.form.clone().filter(|_| chosen == model::MANAGER);
        let raise = std::mem::take(&mut self.slot.raise);
        Some(Shown {
            buttons: model::strip(self.folders.clone()),
            said: said.map(|said| format!("{name}: {said}")),
            seen: Rc::new(Seen {
                screen: chosen.clone(),
                chart: self.chart.clone(),
                view,
            }),
            chosen,
            name,
            form,
            raise,
            drawing,
            painted,
        })
    }

    /// The screens' lamps on a chart of `symbol` and `asset`: what each
    /// answered when told it, never another's. One that owes a newer answer
    /// for too long says it waits.
    #[must_use]
    pub fn lamps(&self, symbol: &str, asset: &str) -> Vec<ScriptLamp> {
        let market = (symbol.to_owned(), asset.to_owned());
        let now = crate::metrics::instant_now();
        let lit = self.screens.iter().filter(|screen| screen.has_lamp);
        lit.filter_map(|screen| {
            let plugin = self.folders.iter().find(|p| p.id == screen.id)?;
            if let Some(fault) = &screen.fault {
                return ScriptLamp::read(plugin, Err(fault));
            }
            let kept = screen.kept.get(&market);
            let answer = kept.and_then(|kept| kept.lamp.as_ref());
            let fresh = kept.is_some_and(|kept| screen.trust(kept.at, now) == Trust::Fresh);
            if fresh {
                return ScriptLamp::read(plugin, Ok(answer?));
            }
            let lit = answer.is_some_and(|answer| !answer.is_null());
            let owed = screen.late(now) || (kept.is_some() && lit);
            owed.then(|| ScriptLamp::waiting(plugin))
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
        let fault = self.chosen().and_then(|s| s.fault.clone());
        fault.or_else(|| self.refused.clone())
    }
}

/// The drawing of a screen that has not answered yet.
fn loading((width, line): (f32, f32)) -> Drawing {
    let line = if line > 0.0 { line } else { 16.0 };
    let width = if width > 0.0 { width } else { 200.0 };
    let text = json!(["text", 0, 0, width, "Loading...", "dim"]);
    model::read(&json!({ "height": line * 2.0, "shapes": [text] }), line)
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
    let marking: Vec<usize> = host.plugin_panel().marking().collect();
    for at in marking {
        let screen = &host.plugin_panel().screens[at];
        if !screen.asks() {
            continue;
        }
        let reads = screen.reads.clone();
        let data = answers(host, reads);
        let now = crate::metrics::instant_now();
        let panel = host.plugin_panel();
        let (dark, market) = (panel.dark, panel.market.clone());
        let asset = Some(&market.1).filter(|asset| !asset.is_empty());
        let screen = &mut panel.screens[at];
        let view = json!({ "dark": dark, "asset": asset, "memo": screen.memo, "data": data });
        let question = Question {
            market,
            view,
            line: 0.0,
        };
        screen.want_marks(question, now);
    }
}

/// Ask the chosen screen to draw what there is now, when that changed.
pub(crate) fn draw<H: PanelHand + ?Sized>(host: &mut H) {
    let Some(screen) = host.plugin_panel().chosen().filter(|s| s.asks()) else {
        return;
    };
    let reads = screen.reads.clone();
    let data = answers(host, reads);
    let now = crate::metrics::instant_now();
    let panel = host.plugin_panel();
    let ((width, line), dark, market) = (panel.size, panel.dark, panel.market.clone());
    let asset = Some(&market.1).filter(|asset| !asset.is_empty());
    let chosen = panel.chosen.as_deref();
    let Some(screen) = panel
        .screens
        .iter_mut()
        .find(|s| Some(s.id.as_str()) == chosen)
    else {
        return;
    };
    let view = json!({ "width": width, "unit": line, "dark": dark,
        "asset": asset, "memo": screen.memo, "data": data });
    screen.want_draw(Question { market, view, line }, now);
}

/// The user pressed the area `id`, or gave the field or list `id` the `value`,
/// on what the chosen screen last drew. It is sent once its script answers.
pub fn press<H: PanelHand + ?Sized>(host: &mut H, id: &str, value: Option<&str>) {
    let now = crate::metrics::instant_now();
    let state = host.plugin_panel();
    state.refused = None;
    let Some(screen) = state.chosen() else {
        return;
    };
    let (chosen, drawn) = (screen.id.clone(), screen.drawn.get(&state.market));
    let press = Press {
        id: id.to_owned(),
        value: value.map(str::to_owned),
        view: drawn.map_or(Value::Null, |drawn| drawn.view.clone()),
        chart: state.chart.clone(),
    };
    state.queue(&chosen, press);
    state.send(now);
}

/// Send the calls of one press. Another chart in view since, and nothing is
/// sent: a call reads the chart it is made on.
fn send_calls<H: PanelHand + ?Sized>(host: &mut H, press: Waiting) {
    let moved = host.plugin_panel().chart != press.chart;
    let plugin = press.plugin;
    // Each once the one before it was taken, over the rows as they are then,
    // not as the screen was told them.
    let sent = press.steps.iter().try_for_each(|step| {
        if moved {
            return Err(ModelError::host(MOVED));
        }
        let rows = rows(host)?;
        let call = model::press_call(&plugin, step, &rows)?;
        host.invoke(call)
            .map(drop)
            .map_err(|refused| ModelError::host(refused.message))
    });
    let state = host.plugin_panel();
    // A refused press keeps no memo: the screen would say it happened. A new
    // press already cleared the last refusal.
    match sent {
        Ok(()) => state.remember(&plugin, press.memo),
        Err(refused) => state.refused = Some(refused.to_string()),
    }
    // The marks and, after a switch, the strip follow on this frame, and the
    // manager has the folders read again at once.
    state.round += 1;
    if plugin == model::MANAGER {
        state.asked = None;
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
pub(crate) mod load_tests;
