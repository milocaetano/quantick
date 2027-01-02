//! `strategy.script.arm`, `.list` and `.disarm`: a JavaScript script from
//! the strategy library armed on one chart's bars, read and removed by
//! id, as named calls. `strategy.script.action.set` runs through the desk
//! (`crate::strategy_desk`) and parses here.
//!
//! A `.js` script fires when its body raises an alert naming its side on a
//! closed bar whose body meets the placement, and runs on the engine the
//! shell lends ([`ScriptTab::runtime`]). It rings, or — once
//! `strategy.script.action.set` says so — places a paper order of a set
//! quantity and protection. Instances live for the session only.
//!
//! The tab's strategies decide (`quantick_session::script_strategies`):
//! whether a script arms, what each instance is doing. What
//! is here is parsing, reading the source through the script library the
//! indicators use, the drawing check a region placement needs, the
//! footprint warmup, and the journal. The tab lends itself through
//! [`MarketTab::script_tab`](crate::market_tab::MarketTab::script_tab).

use crate::call::{Call, CallCx, CallSpec, answer, dock_call};
use quantick_chart::pane_series::PaneSeriesRead;
use quantick_control::error::ControlError;
use quantick_control::registry::{EffectPersistence, IdempotencyPolicy, RegistryError};
use quantick_control::wire::WireU64;
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::authority::{Posture, READ, STRATEGY_MODULE_ID, Spec};
use quantick_control_host::journal::NewEvent;
use quantick_drawings::{DrawingId, DrawingTool, Drawings};
use quantick_engine::{Bar, Side};
use quantick_indicators::script_runtime::is_javascript;
use quantick_session::script_strategies::{
    ArmSpec, OrderQuantity, ScriptArm, ScriptPlacement, ScriptReading, ScriptRuntime, SignalAction,
    SignalOrder,
};
use quantick_session::strategies::TabStrategies;
use quantick_stores::script_library::{LoadedScript, ScriptLibrary};
use quantick_trading::ActionSide;
use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::Path;

use crate::JournalAccess;
use crate::invalid;
use crate::lend::{Family, Lend};
use crate::market_tab::{LentTab, MarketTabHost};
use crate::tabs::{TabDirectory, tab_closed, tab_index};
use quantick_control_wire::readback::{EVERY_FORBIDDEN_TEST, Expect, Readback, journal};
use quantick_control_wire::script::{SCRIPT, SCRIPT_PERMISSIONS, STRATEGY_NAME_MAX_BYTES};

pub const ARM_CAPABILITY_ID: &str = "strategy.script.arm";
pub const LIST_CAPABILITY_ID: &str = "strategy.script.list";
pub const DISARM_CAPABILITY_ID: &str = "strategy.script.disarm";

/// Journaled by every arm that armed; its payload is the [`ArmResult`].
pub const ARMED_EVENT_KIND: &str = "strategy.script.armed";
/// Journaled by every disarm that removed one; its payload is the
/// [`DisarmResult`].
pub const DISARMED_EVENT_KIND: &str = "strategy.script.disarmed";

/// The handler test that arms, lists and disarms through a fake host.
pub const ARM_LIST_DISARM_TEST: &str = "arm_list_and_disarm_a_script_strategy";

/// Where a script may ring. Prices are decimal strings.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Placement {
    /// The rectangle drawing `drawing_id` on the pane marks, while its time
    /// span covers the bar.
    Region { drawing_id: WireU64 },
    /// A fixed band; both edges inside, either order.
    Range { low: String, high: String },
    /// A horizontal line the bar's body must cross in `direction`.
    Line {
        level: String,
        direction: CrossDirection,
    },
    /// Any closed bar.
    Anywhere,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CrossDirection {
    Up,
    Down,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ArmInput {
    /// The tab; absent for the one on screen.
    #[serde(default)]
    pub tab_id: Option<WireU64>,
    /// The chart whose closed bars the script judges; absent for the flow
    /// chart.
    #[serde(default)]
    pub pane_id: Option<WireU64>,
    /// A `.js` file name in the strategy library, as
    /// `strategy.script.list` reports it.
    #[schemars(length(min = 1, max = STRATEGY_NAME_MAX_BYTES))]
    pub script: String,
    /// The side the instance hunts: alerts whose title names the other side
    /// do not ring it.
    pub side: ActionSide,
    pub placement: Placement,
    /// What a firing does; absent rings. This call arms alarms only: an
    /// `order` is refused, since placing orders is the trade tier's — set it
    /// with `strategy.script.action.set`.
    #[serde(default)]
    pub action: Option<FireAction>,
}

/// What a firing does.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FireAction {
    Alarm,
    /// A paper market order.
    Order,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListInput {
    #[serde(default)]
    pub tab_id: Option<WireU64>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DisarmInput {
    #[serde(default)]
    pub tab_id: Option<WireU64>,
    /// The id `strategy.script.arm` answered.
    pub id: WireU64,
}

/// One armed script.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ScriptStrategy {
    /// Stable for the tab's session; never reused.
    pub id: WireU64,
    pub pane_id: WireU64,
    pub script: String,
    pub side: ActionSide,
    pub placement: Placement,
    pub state: ScriptStrategyState,
    /// True while a `watching` instance still runs its warm-up off the
    /// frame: it judges no bar, so it rings and places nothing yet; `status`
    /// says how far it got.
    #[serde(default)]
    pub warming_up: bool,
    /// Why it stopped: `line N: <CODE> <message>` when its script failed at
    /// runtime, otherwise the disarm reason in the badge's words.
    pub disarm_reason: Option<String>,
    /// What the last closed bar did, as the instance's badge line says it.
    pub status: String,
    /// True while `action` is `alarm`: it rings and places nothing.
    pub alarm_only: bool,
    pub action: FireAction,
    /// An order's size in the instrument's units, or `ticket` for the
    /// ticket's quantity when the bar closes. Absent for an alarm.
    pub quantity: Option<String>,
    /// An order's stop distance from the entry, in price. `0` places none,
    /// unless `gain` is `0` too: then the script's entry may state both.
    /// Absent for an alarm.
    pub stop: Option<String>,
    /// An order's target distance from the entry, in price; as `stop`.
    /// Absent for an alarm.
    pub gain: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ScriptStrategyState {
    Watching,
    Disarmed,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ArmResult {
    pub tab_id: WireU64,
    pub strategy: ScriptStrategy,
}

/// The strategy library as the call found it.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LibraryListing {
    /// The folder the launch named (`QUANTICK_STRATEGIES_DIR`), else
    /// `strategies` beside the working directory.
    pub folder: String,
    /// Whether the folder exists and was read. The default folder absent is
    /// `false` with no `error`: there is simply no folder.
    pub found: bool,
    /// Why the folder could not be read; its scripts are then missing here.
    pub error: Option<String>,
    /// The scripts `strategy.script.arm` can name: the bundled ones, then
    /// the folder's `.js` files, sorted.
    pub scripts: Vec<String>,
    /// Those of them whose text has a line opening with `lock(`.
    #[serde(default)]
    pub locks: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ListResult {
    pub tab_id: WireU64,
    pub library: LibraryListing,
    /// Every armed script on the tab, charts in id order, each chart's in
    /// arming order.
    pub armed: Vec<ScriptStrategy>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DisarmResult {
    pub tab_id: WireU64,
    pub id: WireU64,
    /// False when no armed script had the id.
    pub disarmed: bool,
    /// The instance as it stood when removed.
    pub strategy: Option<ScriptStrategy>,
}

/// One chart of a lent tab: the bars a script warms on, and the drawings a
/// region placement must name.
pub struct ScriptPane<'a> {
    pub id: u64,
    pub series: PaneSeriesRead<'a>,
    pub drawings: &'a Drawings<DrawingTool>,
}

/// The folder the library scans when the launch named none, relative to the
/// working directory.
pub const DEFAULT_LIBRARY: &str = "strategies";

/// One open tab, lent for one call: its strategies, its charts with the
/// flow chart first, the library folder the launch named (`None`: the
/// default), and the engine `.js` scripts run on (`None`: refused).
pub struct ScriptTab<'a> {
    pub strategies: &'a mut TabStrategies<DrawingId>,
    pub panes: Vec<ScriptPane<'a>>,
    pub library: Option<&'a str>,
    pub runtime: Option<&'static dyn ScriptRuntime>,
}

impl<'a> ScriptTab<'a> {
    /// Lend a tab from its strategies, the library folder the launch named,
    /// the JavaScript engine the shell lends, and each chart as
    /// `(id, series, drawings)`, the flow chart first.
    pub fn lend(
        strategies: &'a mut TabStrategies<DrawingId>,
        library: Option<&'a str>,
        runtime: Option<&'static dyn ScriptRuntime>,
        panes: impl IntoIterator<Item = (u64, PaneSeriesRead<'a>, &'a Drawings<DrawingTool>)>,
    ) -> Self {
        let panes = (panes.into_iter())
            .map(|(id, series, drawings)| ScriptPane {
                id,
                series,
                drawings,
            })
            .collect();
        Self {
            strategies,
            panes,
            library,
            runtime,
        }
    }
}

/// The tabs as these calls reach them.
pub trait ScriptStrategyHost: TabDirectory {
    /// The tab at `index`, a position the directory gave.
    fn script_tab(&mut self, index: usize) -> Option<ScriptTab<'_>>;
}

/// A window reaches a tab's strategies through the tab it lends.
impl<T: MarketTabHost + ?Sized> ScriptStrategyHost for T {
    fn script_tab(&mut self, index: usize) -> Option<ScriptTab<'_>> {
        let LentTab { tab, .. } = self.market_tab_mut(index)?;
        tab.script_tab()
    }
}

/// # Errors
/// A capability is already docked.
pub fn register<H, A>(registry: &mut ActionRegistry<H, A>) -> Result<(), RegistryError>
where
    H: ScriptStrategyHost + Lend<ScriptListing> + ?Sized,
    A: JournalAccess,
{
    dock_call::<ArmInput, _, _>(registry)?;
    dock_call::<ListInput, _, _>(registry)?;
    dock_call::<DisarmInput, _, _>(registry)
}

/// What every `strategy.*` read asks.
pub(crate) const READ_PERMISSIONS: &[&str] =
    &["observe", "observe.indicators", "observe.user_text"];

/// An action in the indicator-script tier, gone with the session.
pub(crate) const SCRIPT_ACTION: Posture = Posture {
    persistence: EffectPersistence::Transient,
    ..SCRIPT
};

const ARMED_TWICE: &str = "Each arm adds one instance with a new id, so arming twice rings twice; no retry key can make that safe. Read strategy.script.list, or the strategy.script.armed events after a cursor taken before the call, before retrying one whose answer was lost.";

impl<H: ScriptStrategyHost + ?Sized> Call<H> for ArmInput {
    type Input = Self;
    type Answer = ArmResult;

    const SPEC: CallSpec = CallSpec::journaled(
        Spec {
            id: ARM_CAPABILITY_ID,
            module: STRATEGY_MODULE_ID,
            title: "Arm a script strategy",
            description: "Loads a .js file from the strategy library and arms it as an alarm on one chart's closed bars: an alert its body raises for the side asked rings the alarm when the bar's body meets the placement (a drawn rectangle, a fixed range, a line crossed one way, or anywhere). Any other file is refused. A script that does not load or declares what its contract does not allow is refused with the reason, as `<CODE> line N: <message>`; an indicator() alarm can never be switched to orders. Places no order: an `action` of `order` is refused, and strategy.script.action.set, in the trade tier, switches an armed instance to orders. A runtime error later disarms that instance alone; strategy.script.list shows the reason. Journaled as strategy.script.armed. Lives for the session.",
            permissions: SCRIPT_PERMISSIONS,
            stale_input_safety: Some(ARMED_TWICE),
            posture: SCRIPT_ACTION,
            pagination: None,
        },
        ARMED_EVENT_KIND,
    );

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        _cx: &mut CallCx<'_, A>,
    ) -> Result<ArmResult, ControlError> {
        if input.action == Some(FireAction::Order) {
            return Err(invalid(ORDER_ARM));
        }
        let spec = ArmSpec {
            placement: place_of(&input.placement)?,
            ..ArmSpec::alarm(input.side.into_engine())
        };
        let (tab_id, readings) = arm_on(
            host,
            &Arming {
                tab_id: input.tab_id,
                pane_id: input.pane_id,
                script: &input.script,
                specs: &[spec],
            },
        )?;
        let reading = readings
            .first()
            .ok_or_else(|| invalid("nothing was armed"))?;
        Ok(ArmResult {
            tab_id: WireU64::new(tab_id),
            strategy: strategy(reading),
        })
    }
}

/// One arm as `strategy.script.arm` and `script.enable` ask it: a library
/// script on one chart, one instance per spec.
pub(crate) struct Arming<'a> {
    pub(crate) tab_id: Option<WireU64>,
    pub(crate) pane_id: Option<WireU64>,
    pub(crate) script: &'a str,
    pub(crate) specs: &'a [ArmSpec<DrawingId>],
}

/// Arm `arming` on its tab: the tab's id and one reading per spec, in order.
///
/// # Errors
/// The tab, chart, placement drawing or script is not there, or the session
/// refuses the script.
pub(crate) fn arm_on<H: ScriptStrategyHost + ?Sized>(
    host: &mut H,
    arming: &Arming<'_>,
) -> Result<(u64, Vec<ScriptReading<DrawingId>>), ControlError> {
    let index = tab_index(host, arming.tab_id)?;
    let tab_id = host.tab_id_at(index);
    let ScriptTab {
        strategies,
        panes,
        library,
        runtime,
    } = host.script_tab(index).ok_or_else(tab_closed)?;
    let pane = match arming.pane_id {
        None => panes.first(),
        Some(id) => panes.iter().find(|pane| pane.id == id.get()),
    }
    .ok_or_else(|| invalid("the tab has no such chart; omit pane_id for the flow chart"))?;
    for spec in arming.specs {
        if let ScriptPlacement::Region(drawing) = spec.placement {
            let closed = pane.series.closed_slots();
            quantick_drawings::alert_geometry::check_arm(pane.drawings, drawing, closed)
                .map_err(|refusal| invalid(format!("drawing {}: {refusal}", drawing.0)))?;
        }
    }
    let source = load_source(library, arming.script)?;
    let mut readings = Vec::new();
    for spec in arming.specs {
        let request = ScriptArm {
            pane_id: pane.id,
            script: arming.script,
            source: &source,
            runtime,
            spec: *spec,
        };
        let reading = strategies
            .arm_script(request, || chart_warmup(&pane.series))
            .map_err(invalid)?;
        readings.push(reading);
    }
    Ok((tab_id, readings))
}

/// The text of library script `name` in the folder the launch named.
///
/// # Errors
/// The library does not have it, or its file cannot be read.
pub(crate) fn load_source(folder: Option<&str>, name: &str) -> Result<String, ControlError> {
    let (scripts, read) = library_of(folder);
    match scripts.load(name) {
        LoadedScript::Read { text, .. } => Ok(text),
        LoadedScript::Unreadable { message, .. } => Err(invalid(message)),
        LoadedScript::Missing { message } => Err(invalid(match read {
            _ if !is_javascript(name) => message,
            Err(folder) => format!("{message}; {folder}; strategy.script.list names the folder"),
            Ok(_) => format!("{message}; strategy.script.list names what is"),
        })),
    }
}

/// Placing orders is the trade tier's; this call sits in the script tier.
const ORDER_ARM: &str = "strategy.script.arm arms alarms only: arm it, then switch it to orders with strategy.script.action.set";

impl<H: ScriptStrategyHost + Lend<ScriptListing> + ?Sized> Call<H> for ListInput {
    type Input = Self;
    type Answer = ListResult;

    const SPEC: CallSpec = CallSpec::traced(Spec {
        id: LIST_CAPABILITY_ID,
        module: STRATEGY_MODULE_ID,
        title: "List script strategies",
        description: "Reads the strategy library (the bundled scripts, the folder's .js files, sorted, then each plugin folder's as `<plugin id>/<file>`: what strategy.script.arm accepts) and every script strategy armed on the tab: its id, chart, script, side, placement, whether it is watching or disarmed and why, its badge line, and what a firing does — an alarm, or an order with its quantity, stop and gain. The library is as last read, about a second old: a script saved just now may not be listed yet. Changes nothing.",
        permissions: READ_PERMISSIONS,
        stale_input_safety: None,
        posture: READ,
        pagination: None,
    });

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        _cx: &mut CallCx<'_, A>,
    ) -> Result<ListResult, ControlError> {
        let index = tab_index(host, input.tab_id)?;
        let tab_id = host.tab_id_at(index);
        let last_read = host.lend().0.cloned();
        let tab = host.script_tab(index).ok_or_else(tab_closed)?;
        tab.strategies.catch_up_scripts();
        // Read here only before the first look has answered.
        let now = || listing(tab.library, &scan(tab.library));
        Ok(ListResult {
            tab_id: WireU64::new(tab_id),
            library: last_read.unwrap_or_else(now),
            armed: tab
                .strategies
                .script_readings()
                .iter()
                .map(strategy)
                .collect(),
        })
    }
}

const DISARMED_ONCE: &str = "Disarming names one instance by id, and a second disarm of the same id reports it was not there.";

impl<H: ScriptStrategyHost + ?Sized> Call<H> for DisarmInput {
    type Input = Self;
    type Answer = DisarmResult;

    const SPEC: CallSpec = CallSpec::traced(Spec {
        id: DISARM_CAPABILITY_ID,
        module: STRATEGY_MODULE_ID,
        title: "Disarm a script strategy",
        description: "Removes one armed script strategy by the id strategy.script.arm answered; it rings no more. An id no instance has answers disarmed: false. Journaled as strategy.script.disarmed.",
        permissions: SCRIPT_PERMISSIONS,
        stale_input_safety: Some(DISARMED_ONCE),
        posture: SCRIPT_ACTION,
        pagination: None,
    });

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<DisarmResult, ControlError> {
        let index = tab_index(host, input.tab_id)?;
        let tab_id = host.tab_id_at(index);
        let tab = host.script_tab(index).ok_or_else(tab_closed)?;
        let removed = tab.strategies.disarm_script(input.id.get());
        let result = DisarmResult {
            tab_id: WireU64::new(tab_id),
            id: input.id,
            disarmed: removed.is_some(),
            strategy: removed.as_ref().map(strategy),
        };
        if result.disarmed {
            let answer = answer(&result)?;
            cx.access.record_event(NewEvent::by(
                STRATEGY_MODULE_ID,
                DISARMED_EVENT_KIND,
                cx.actor,
                answer,
            ));
        }
        Ok(result)
    }
}

/// The library over the folder the launch named, scanned for this call: a
/// script dropped in arms without a restart.
///
/// How the folder read is labelled rather than lost: `Ok(false)` for the
/// default folder that does not exist (no folder, not a fault), `Err` for one
/// that cannot be read — the bundled scripts stand in for both.
pub(crate) fn library_of(folder: Option<&str>) -> (ScriptLibrary, Result<bool, FolderUnreadable>) {
    let path = Path::new(folder.unwrap_or(DEFAULT_LIBRARY));
    let (library, read) = ScriptLibrary::scan_reporting(path, folder.is_none());
    let read = read.map_err(|error| FolderUnreadable {
        cause: error.to_string(),
    });
    (library, read)
}

/// The strategy library folder exists but could not be read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("the strategy library folder cannot be read: {cause}")]
pub(crate) struct FolderUnreadable {
    cause: String,
}

/// The library as the window last read it, `None` before its first read.
pub struct LastListing<'a>(pub Option<&'a LibraryListing>);

/// The family `strategy.script.list` borrows it by.
pub struct ScriptListing;

impl Family for ScriptListing {
    type Lent<'a> = LastListing<'a>;
}

/// One scan of the library and one load of each of its scripts.
pub(crate) type Scan = (
    ScriptLibrary,
    Result<bool, FolderUnreadable>,
    Vec<LoadedScript>,
);

pub(crate) fn scan(folder: Option<&str>) -> Scan {
    let (library, read) = library_of(folder);
    let entries = 0..library.entries().len();
    let loaded = entries.filter_map(|at| library.load_at(at)).collect();
    (library, read, loaded)
}

pub(crate) fn listing(folder: Option<&str>, (library, read, loaded): &Scan) -> LibraryListing {
    let scripts: Vec<String> = (library.entries().iter())
        .filter(|entry| is_javascript(&entry.name))
        .map(|entry| entry.name.clone())
        .collect();
    let lock = |name: &&String| {
        let found = library.index_of(name).and_then(|at| loaded.get(at));
        matches!(found, Some(LoadedScript::Read { text, .. })
            if text.lines().any(|line| line.starts_with("lock(")))
    };
    LibraryListing {
        folder: folder.unwrap_or(DEFAULT_LIBRARY).to_owned(),
        found: *read == Ok(true),
        error: read.as_ref().err().map(ToString::to_string),
        locks: scripts.iter().filter(lock).cloned().collect(),
        scripts,
    }
}

/// Every closed bar the pane shows with its footprint POC, oldest first,
/// venue candles included: what the chart's own copy of a script ran over, so
/// an armed one carries the same `cvd` and `ta.*` values.
pub(crate) fn chart_warmup(series: &PaneSeriesRead<'_>) -> Vec<(Bar, Option<Decimal>)> {
    (series.closed_footprint_bars().into_iter())
        .map(|closed| (closed.bar, closed.poc))
        .collect()
}

/// The pane's last `depth` closed live bars with their footprint POC, oldest
/// first: what warms a drawn instance, whose ruler never measures a venue
/// candle.
pub(crate) fn footprint_warmup(
    series: &PaneSeriesRead<'_>,
    depth: usize,
) -> Vec<(Bar, Option<Decimal>)> {
    let live = series.state.bars().len();
    (live.saturating_sub(depth)..live)
        .map(|index| {
            let closed = series.footprint_bar(index);
            (closed.bar, closed.poc)
        })
        .collect()
}

/// The action `strategy.script.action.set` names, as the session takes it.
///
/// # Errors
/// An order with no quantity, a quantity that is neither a number nor
/// `ticket`, a distance that is not a decimal, or quantity, stop or gain
/// sent with an alarm. Sizes and signs are the session's to refuse.
pub fn signal_action(
    action: FireAction,
    quantity: Option<&str>,
    stop: Option<&str>,
    gain: Option<&str>,
) -> Result<SignalAction, ControlError> {
    if action == FireAction::Alarm {
        return match (quantity, stop, gain) {
            (None, None, None) => Ok(SignalAction::Alarm),
            _ => Err(invalid(
                "quantity, stop and gain size an order; an alarm takes none",
            )),
        };
    }
    SignalOrder::parse(quantity, stop, gain)
        .map(SignalAction::Order)
        .map_err(invalid)
}

/// `action` as the wire words it: what fires, then an order's quantity,
/// stop and gain.
pub(crate) fn action_words(
    action: SignalAction,
) -> (FireAction, Option<String>, Option<String>, Option<String>) {
    let SignalAction::Order(order) = action else {
        return (FireAction::Alarm, None, None, None);
    };
    let quantity = match order.quantity {
        OrderQuantity::Fixed(count) => count.normalize().to_string(),
        OrderQuantity::Ticket => OrderQuantity::TICKET_WORD.to_owned(),
    };
    let word = |distance: Decimal| Some(distance.normalize().to_string());
    (
        FireAction::Order,
        Some(quantity),
        word(order.stop),
        word(order.gain),
    )
}

fn price(field: &'static str, text: &str) -> Result<Decimal, ControlError> {
    SignalOrder::parse_price(field, text).map_err(invalid)
}

pub(crate) fn place_of(placement: &Placement) -> Result<ScriptPlacement<DrawingId>, ControlError> {
    Ok(match placement {
        Placement::Region { drawing_id } => ScriptPlacement::Region(DrawingId(drawing_id.get())),
        Placement::Range { low, high } => ScriptPlacement::Range {
            a: price("low", low)?,
            b: price("high", high)?,
        },
        Placement::Line { level, direction } => ScriptPlacement::Line {
            level: price("level", level)?,
            rising: *direction == CrossDirection::Up,
        },
        Placement::Anywhere => ScriptPlacement::Anywhere,
    })
}

pub(crate) fn placement(place: ScriptPlacement<DrawingId>) -> Placement {
    match place {
        ScriptPlacement::Region(drawing) => Placement::Region {
            drawing_id: WireU64::new(drawing.0),
        },
        ScriptPlacement::Range { a, b } => Placement::Range {
            low: a.min(b).to_string(),
            high: a.max(b).to_string(),
        },
        ScriptPlacement::Line { level, rising } => Placement::Line {
            level: level.to_string(),
            direction: if rising {
                CrossDirection::Up
            } else {
                CrossDirection::Down
            },
        },
        ScriptPlacement::Anywhere => Placement::Anywhere,
    }
}

pub(crate) fn strategy(reading: &ScriptReading<DrawingId>) -> ScriptStrategy {
    let (action, quantity, stop, gain) = action_words(reading.action);
    ScriptStrategy {
        id: WireU64::new(reading.id),
        pane_id: WireU64::new(reading.pane_id),
        script: reading.script.clone(),
        side: match reading.side {
            Side::Buy => ActionSide::Buy,
            Side::Sell => ActionSide::Sell,
        },
        placement: placement(reading.place),
        state: if reading.disarm_reason.is_none() {
            ScriptStrategyState::Watching
        } else {
            ScriptStrategyState::Disarmed
        },
        warming_up: reading.warming_up,
        disarm_reason: reading.disarm_reason.clone(),
        status: reading.status.clone(),
        alarm_only: action == FireAction::Alarm,
        action,
        quantity,
        stop,
        gain,
    }
}

/// How a client reconciles an arm or a disarm whose answer it lost.
pub const READBACKS: &[Readback] = &[
    journal(
        ARM_CAPABILITY_ID,
        IdempotencyPolicy::Forbidden,
        ARMED_EVENT_KIND,
        "payload.strategy.id",
        "an event after the pre-call cursor names the armed instance, its script and placement as the call asked",
        &[ARM_LIST_DISARM_TEST, EVERY_FORBIDDEN_TEST],
    ).replays(1, Expect::Stays, r#"{"script": "keyed.js", "side": "buy", "placement": {"kind": "anywhere"}}"#),
    journal(
        DISARM_CAPABILITY_ID,
        IdempotencyPolicy::Forbidden,
        DISARMED_EVENT_KIND,
        "payload.id",
        "an event after the pre-call cursor carries the id the call named",
        &[ARM_LIST_DISARM_TEST, EVERY_FORBIDDEN_TEST],
    ).replays(1, Expect::Stays, r#"{"id": "1"}"#),
];

#[cfg(test)]
#[path = "script_strategy_tests.rs"]
pub(crate) mod tests;
