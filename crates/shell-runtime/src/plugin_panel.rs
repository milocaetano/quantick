//! The drawer's plugin panel over the workspace: which plugin folder shows, its
//! screen run on the lock scripts' engine and limits, when it draws again, and
//! what a press sends.
//!
//! Contract: the script is called when what it is told changed or after a
//! press, never per frame. A fault stops this panel alone, until its files
//! change. A press is the only thing that sends a call, each through
//! [`Hand::invoke`] once `quantick_ui_model::plugin_panel` admits it.
//! Owner: `quantick-shell-runtime`.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use quantick_control_handlers::lend::{Family, Lend};
use quantick_control_handlers::tab_doors::TabHooks;
use quantick_control_handlers::{lock_script, script_strategy::library_of};
use quantick_control_wire::command::{CommandId, Invoke};
use quantick_control_wire::lock_script::{ANSWERS, AnswersInput};
use quantick_indicators::javascript::{LIMITS, LockDeclaration};
use quantick_indicators::script_runtime::{Script, ScriptFault, is_javascript};
use quantick_session::tab::Tab;
use quantick_stores::plugins::{PluginRegistry, root};
use quantick_stores::script_library::LoadedScript;
use quantick_ui_model::plugin_panel::{self as model, Drawing};
use serde_json::{Value, json};

use crate::hand_calls::Hand;
use crate::workspace_owners::WorkspaceOwners;

/// How long the folders and the panel's facts are trusted.
const LOOK: Duration = Duration::from_secs(1);

/// What the screen is run behind, on the first line of the first file so that
/// every line keeps its number.
const PRELUDE: &str = "var __screen; function screen(s) { __screen = s; } \
     function __drawer(view) { return __screen.drawer(view); } \
     function __press(p) { return __screen.press(p.id, p.value, p.view); } ";

/// The panel between frames.
#[derive(Default)]
pub struct PluginPanel {
    /// The plugins with a screen, by id and name.
    folders: Vec<(String, String)>,
    chosen: Option<String>,
    /// The plugin whose screen is loaded, and its files by name and text.
    loaded: (String, Vec<(String, String)>),
    /// `None` before a load and once a fault stopped it.
    script: Option<Box<dyn Script>>,
    looked: Option<Instant>,
    open: bool,
    /// The panel's width and line height, in points.
    size: (f32, f32),
    memo: Value,
    /// What each text read declares as a lock.
    declared: BTreeMap<String, Option<Value>>,
    view: Value,
    drawing: Drawing,
    fault: Option<String>,
    refused: Option<String>,
}

/// What one frame paints.
#[derive(Clone)]
pub struct Shown {
    pub title: String,
    /// Every plugin with a screen, by id and name.
    pub folders: Vec<(String, String)>,
    pub drawing: Drawing,
    /// A fault of the screen, a refused press or shapes left out.
    pub said: Option<String>,
}

/// The panel's family.
pub struct Panels;

impl Family for Panels {
    type Lent<'a> = PanelDesk<'a>;
}

/// The panel, the chart in view's asset, every open chart's and the launch's
/// strategy library.
pub struct PanelDesk<'a> {
    pub panel: &'a mut PluginPanel,
    pub asset: String,
    pub assets: Vec<String>,
    pub library: Option<&'a str>,
}

impl<'a, S: TabHooks + 'static, C> From<WorkspaceOwners<'a, S, C>> for PanelDesk<'a> {
    fn from(owners: WorkspaceOwners<'a, S, C>) -> Self {
        let runtime = owners.runtime;
        let config = &*owners.config;
        let asset_of = |tab: &Tab<S>| {
            let (venue, symbol) = quantick_ui_model::tab_layout::market_of(tab);
            config.market_asset(venue, symbol)
        };
        let asset = asset_of(runtime.active_tab());
        let assets = runtime
            .tabs
            .iter_with_ids_mut()
            .map(|(_, tab)| asset_of(tab));
        PanelDesk {
            assets: assets.collect(),
            asset,
            panel: &mut runtime.plugin_panel,
            library: S::strategy_library(),
        }
    }
}

/// The host the panel's acts run against.
pub trait PanelHand: Hand + Lend<Panels> {}
impl<H: Hand + Lend<Panels> + ?Sized> PanelHand for H {}

fn panel<H: PanelHand + ?Sized>(host: &mut H) -> &mut PluginPanel {
    Lend::<Panels>::lend(host).panel
}

/// The panel for this frame, its tab `open` or not; `None` while no plugin has
/// a screen.
pub fn shown<H: PanelHand + ?Sized>(host: &mut H, open: bool) -> Option<Shown> {
    let now = crate::metrics::instant_now();
    let state = panel(host);
    let opened = open && !std::mem::replace(&mut state.open, open);
    let due = (state.looked).is_none_or(|at| now.saturating_duration_since(at) >= LOOK);
    if due || opened {
        state.looked = Some(now);
        look(host, open);
    }
    let state = panel(host);
    let chosen = state.chosen.as_deref()?;
    let title = state.folders.iter().find(|(id, _)| id == chosen)?.1.clone();
    let unknown = &state.drawing.unknown;
    let unknown = (!unknown.is_empty()).then(|| format!("unknown shapes: {}", unknown.join(", ")));
    Some(Shown {
        said: state
            .said()
            .or(unknown)
            .map(|said| format!("{title}: {said}")),
        title,
        folders: state.folders.clone(),
        drawing: state.drawing.clone(),
    })
}

/// The panel is `width` points wide, its text lines `line` high.
pub fn resize<H: PanelHand + ?Sized>(host: &mut H, width: f32, line: f32) {
    let state = panel(host);
    if state.size != (width, line) {
        state.size = (width, line);
        state.looked = None;
    }
}

/// Show the panel of the plugin `id`.
pub fn choose<H: PanelHand + ?Sized>(host: &mut H, id: &str) {
    let state = panel(host);
    state.chosen = Some(id.to_owned());
    state.looked = None;
}

/// Read the plugin folders again, and with the tab open draw.
fn look<H: PanelHand + ?Sized>(host: &mut H, open: bool) {
    let registry = root().map(PluginRegistry::discover).unwrap_or_default();
    let screens = registry.script_folders();
    let screens: Vec<_> = screens.filter(|p| !p.manifest.screen.is_empty()).collect();
    let state = panel(host);
    state.folders = (screens.iter())
        .map(|p| (p.manifest.id.clone(), p.manifest.name.clone()))
        .collect();
    let chosen = (screens.iter())
        .find(|p| Some(&p.manifest.id) == state.chosen.as_ref())
        .or_else(|| screens.first());
    let Some(plugin) = chosen else {
        state.chosen = None;
        return;
    };
    state.chosen = Some(plugin.manifest.id.clone());
    if !open {
        return;
    }
    match plugin.screen_files() {
        Ok(files) => {
            state.load(&plugin.manifest.id, files);
            draw(host);
        }
        Err(why) => state.fault = Some(why),
    }
}

impl PluginPanel {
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
        let loaded = crate::scripts::lock_script_runtime().load(&source, LIMITS);
        let script = loaded.map_err(|fault| self.fault = Some(said(&fault, &files)));
        self.script = script.ok();
        self.loaded = (id.to_owned(), files);
    }

    /// Why the screen is stopped or a press was refused.
    #[must_use]
    pub fn said(&self) -> Option<String> {
        self.fault.clone().or_else(|| self.refused.clone())
    }

    /// Call `hook` of the screen; a fault stops it.
    fn call(&mut self, hook: &str, input: &Value) -> Option<Value> {
        let answer = self.script.as_mut()?.call(hook, input, LIMITS.fuel);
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

/// The watched rows as `trade.lock.script.answers` lists them.
fn rows<H: PanelHand + ?Sized>(host: &mut H) -> Result<Vec<Value>, String> {
    let input = AnswersInput {
        after: None,
        limit: Some(1),
    };
    let call = Invoke::new(CommandId::new(ANSWERS.id), &input);
    let mut answer = host.invoke(call).map_err(|refused| refused.message)?;
    match answer["locks"].take() {
        Value::Array(rows) => Ok(rows),
        _ => Err("the rows could not be read".to_owned()),
    }
}

/// Tell the screen what there is now, and draw it when that changed.
fn draw<H: PanelHand + ?Sized>(host: &mut H) {
    let mut rows = rows(host).unwrap_or_default();
    let PanelDesk {
        panel,
        asset,
        mut assets,
        library,
    } = Lend::<Panels>::lend(host);
    let id = panel.loaded.0.clone();
    let reaches = |script: &Value| model::reaches(&id, script.as_str().unwrap_or_default());
    rows.retain(|row| reaches(&row["script"]));
    assets.extend(
        rows.iter()
            .filter_map(|row| row["asset"].as_str().map(str::to_owned)),
    );
    assets.sort();
    assets.dedup();
    let (library, _) = library_of(library);
    let mut scripts = Vec::new();
    for entry in library.list() {
        let name = &entry.name;
        if !model::reaches(&id, name) || !is_javascript(name) {
            continue;
        }
        let LoadedScript::Read { text, .. } = library.load(name) else {
            continue;
        };
        let lock = panel.declared.entry(text).or_insert_with_key(|text| {
            let runtime = crate::scripts::lock_hint_runtime();
            let lock = LockDeclaration::load(runtime, text).ok()?;
            Some(json!({ "title": lock.title, "inputs": lock_script::declared(&lock) }))
        });
        if let Some(mut lock) = lock.clone() {
            lock["id"] = json!(name);
            scripts.push(lock);
        }
    }
    let (width, line) = panel.size;
    let view = json!({
        "width": width, "unit": line, "chartAsset": asset, "assets": assets,
        "scripts": scripts, "rows": rows, "memo": panel.memo,
    });
    if view == panel.view {
        return;
    }
    panel.view = view.clone();
    if let Some(answer) = panel.call("__drawer", &view) {
        panel.drawing = model::read(&answer, line);
    }
}

/// The user pressed the area `id`, or gave the field or list `id` the `value`.
pub fn press<H: PanelHand + ?Sized>(host: &mut H, id: &str, value: Option<&str>) {
    let state = panel(host);
    state.refused = None;
    let input = json!({ "id": id, "value": value, "view": state.view });
    let Some(mut answer) = state.call("__press", &input) else {
        return;
    };
    if !answer["memo"].is_null() {
        state.memo = answer["memo"].take();
    }
    let plugin = state.loaded.0.clone();
    let steps = match answer["do"].take() {
        Value::Array(steps) => steps,
        Value::Null => Vec::new(),
        step => vec![step],
    };
    // Each once the one before it was taken, over the rows as they are then.
    let sent = steps.iter().try_for_each(|step| {
        let rows = rows(host)?;
        let text = |row: &Value, key: &str| row[key].as_str().unwrap_or_default().to_owned();
        let rows: Vec<_> = (rows.iter())
            .map(|row| (text(row, "row"), text(row, "script")))
            .collect();
        let call = model::press_call(&plugin, step, &rows)?;
        host.invoke(call)
            .map(drop)
            .map_err(|refused| refused.message)
    });
    let state = panel(host);
    state.refused = sent.err();
    state.looked = Some(crate::metrics::instant_now());
    draw(host);
}
