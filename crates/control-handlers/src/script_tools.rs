//! The `script.*` family: an agent writes a JavaScript indicator, alarm,
//! strategy or lock without a mouse. `script.api` hands it the contract and a
//! template of one kind ([`api`]), `script.check` runs a source over the
//! chart's closed bars or asks a lock sample questions, `script.save` keeps it
//! in a library, and `script.enable` arms or disarms an alarm or strategy by
//! its file name. `trade.lock.script.watch` watches a saved lock.
//!
//! How often an armed script may ring is the arm's [`Repeat`], never the
//! script's.
//!
//! The tab's strategies, charts and engine arrive through
//! [`ScriptStrategyHost`], the indicator library through [`Lend<Indicators>`].
//! The arm and the library read are `strategy.script.arm`'s own
//! ([`arm_on`], [`load_source`]).

pub mod api;

use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec, dock_call};
use crate::indicator_host::Indicators;
use crate::invalid;
use crate::lend::Lend;
use crate::script_strategy::{
    Arming, Placement, READ_PERMISSIONS, SCRIPT_ACTION, ScriptStrategy, ScriptStrategyHost,
    ScriptTab, arm_on, library_of, place_of, strategy,
};
use crate::tabs::{tab_closed, tab_index};
use quantick_control::error::ControlError;
use quantick_control::registry::{IdempotencyPolicy, RegistryError};
use quantick_control::wire::{CanonicalDecimal, WireU64, canonical_f64};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::authority::{READ, SCRIPT_TOOLS_MODULE_ID, Spec};
use quantick_control_wire::readback::{EVERY_FORBIDDEN_TEST, Expect, Readback, journal};
use quantick_control_wire::script::{SCRIPT, SCRIPT_MAX_BYTES, SCRIPT_PERMISSIONS};
use quantick_drawings::DrawingId;
use quantick_engine::Side;
use quantick_indicators::javascript::{JS_LOCK, LockAnswer, LockScript, SAMPLE_FIGURES, TEMPLATES};
use quantick_indicators::script_runtime::{CONTRACT, ScriptRuntime, is_javascript, not_javascript};
use quantick_paper::plugin_api::notices::YesNo;
use quantick_script_lint::{Diagnostic, Severity};
use quantick_session::script_draft::{self, Diagnostic as DraftDiagnostic, DraftInput, PlotStats};
use quantick_session::script_strategies::{ArmSpec, RepeatPolicy, ScriptPlacement};
use quantick_trading::ActionSide;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const API_CAPABILITY_ID: &str = "script.api";
pub const CHECK_CAPABILITY_ID: &str = "script.check";
pub const SAVE_CAPABILITY_ID: &str = "script.save";
pub const ENABLE_CAPABILITY_ID: &str = "script.enable";

/// Journaled by every save; its payload is the [`SaveResult`].
pub const SAVED_EVENT_KIND: &str = "script.saved";
/// Journaled by every enable; its payload is the [`EnableResult`].
pub const ENABLED_EVENT_KIND: &str = "script.enabled";

/// The handler test that pins what a save and an enable refuse.
pub const SAVE_ENABLE_TEST: &str = "save_and_enable_refuse_what_they_cannot_take";

/// The most closed bars a check runs over, newest last.
pub const CHECK_BARS: usize = 500;
/// The most marks a check answers, newest kept.
pub const MAX_MARKS: usize = 100;
/// The longest quiet a repeat rule may ask for, in bars.
pub const MAX_QUIET_BARS: u32 = 1_000;

/// How often an armed script may ring.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Repeat {
    /// At most once per closed bar.
    #[default]
    OncePerBar,
    /// After a ring, the next `bars` closed bars stay quiet.
    QuietBars {
        #[schemars(range(min = 1, max = MAX_QUIET_BARS))]
        bars: u32,
    },
    /// After a ring, quiet for `seconds` of market time.
    QuietSeconds {
        #[schemars(range(min = 1, max = 3600))]
        seconds: u32,
    },
    /// One ring, then never again while it stays armed.
    Once,
}

impl Repeat {
    fn policy(self) -> Result<RepeatPolicy, ControlError> {
        Ok(match self {
            Self::OncePerBar => RepeatPolicy::OncePerBar,
            Self::QuietBars { bars } if (1..=MAX_QUIET_BARS).contains(&bars) => {
                RepeatPolicy::QuietBars { bars }
            }
            Self::QuietSeconds { seconds } if (1..=3_600).contains(&seconds) => {
                RepeatPolicy::Cooldown {
                    millis: u64::from(seconds) * 1_000,
                }
            }
            Self::Once => RepeatPolicy::Once,
            Self::QuietBars { .. } | Self::QuietSeconds { .. } => {
                return Err(invalid("quiet takes 1 to 1000 bars, or 1 to 3600 seconds"));
            }
        })
    }
}

/// What a script is: where `script.save` keeps it.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ScriptRole {
    /// `indicator()` that draws: the indicator library, attachable to a chart.
    Indicator,
    /// `indicator()` whose `alert()` rings once armed: the strategy library.
    Alarm,
    /// `strategy()`: the strategy library.
    Strategy,
    /// `lock()`: the strategy library, watched by `trade.lock.script.watch`.
    Lock,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ApiInput {}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Template {
    pub role: ScriptRole,
    pub source: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ApiResult {
    /// `quantick.d.ts`: every name a script may call and read.
    pub contract: String,
    /// One complete script per role, each loading as written.
    pub templates: Vec<Template>,
    /// The calls that take a script from text to armed.
    pub steps: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CheckInput {
    /// JavaScript source, as a `.js` file holds it.
    #[schemars(length(min = 1, max = SCRIPT_MAX_BYTES))]
    pub source: String,
    /// The tab; absent for the one on screen.
    #[serde(default)]
    pub tab_id: Option<WireU64>,
    /// The chart whose bars it runs over; absent for the flow chart.
    #[serde(default)]
    pub pane_id: Option<WireU64>,
    /// The rule the ring count follows; absent for once per bar.
    #[serde(default)]
    pub repeat: Option<Repeat>,
}

/// One plot over the checked bars.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PlotSummary {
    pub title: String,
    /// Bars where it drew a number.
    pub drawn: u32,
    /// Decimal strings, at [`PLOT_DECIMAL_PLACES`]: the wire carries no floats.
    pub min: Option<CanonicalDecimal>,
    pub max: Option<CanonicalDecimal>,
    /// The newest bar's value; absent for NaN.
    pub last: Option<CanonicalDecimal>,
}

/// Places a plot statistic keeps: enough for any price, few enough to keep
/// float noise out.
pub const PLOT_DECIMAL_PLACES: u32 = 6;

impl From<PlotStats> for PlotSummary {
    fn from(plot: PlotStats) -> Self {
        let decimal =
            |value: Option<f64>| value.and_then(|value| canonical_f64(value, PLOT_DECIMAL_PLACES));
        Self {
            title: plot.title,
            drawn: u32::try_from(plot.drawn).unwrap_or(u32::MAX),
            min: decimal(plot.min),
            max: decimal(plot.max),
            last: decimal(plot.last),
        }
    }
}

/// Where an alert would have rung.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Mark {
    /// The bar's close time, exchange milliseconds.
    pub close_ms: i64,
    /// The bar's close, a decimal string.
    pub price: String,
    pub side: ActionSide,
}

/// The bars of one timeframe a lock reads for each order.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LockReads {
    /// As the chart writes it: `1m`.
    pub timeframe: String,
    pub bars: u32,
}

/// One thing a lock said, and every sample question it said it to.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SampleAnswer {
    /// `nothing`, `warn: why`, `trim 1: why`, `refuse: why` or
    /// `fault CODE line N: what`.
    pub answer: String,
    /// Such as `buy entry, flat, price not known`.
    pub questions: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CheckResult {
    /// True when the script loaded, ran on every bar, or answered every sample
    /// question of a lock, and reading it found no error. A fact in
    /// `unchecked` alone leaves it true.
    pub ok: bool,
    /// Each problem as `CODE line N: what. Fix: how.`, those found by
    /// reading the source (`JS_CHECK`) before those of the run.
    pub errors: Vec<String>,
    /// What reading the source found, without running it: syntax errors and
    /// unknown names with their positions, errors first; the first 100.
    pub diagnostics: Vec<Diagnostic>,
    /// The declared title; absent when it did not load.
    pub title: Option<String>,
    /// The role its declaration allows: `strategy` for `strategy()`, `lock`
    /// for `lock()`, else `indicator` (an alarm is an indicator that is armed).
    pub declared: Option<ScriptRole>,
    pub inputs: Vec<String>,
    /// The bars a lock reads, by timeframe; empty for every other role.
    pub reads: Vec<LockReads>,
    /// What a lock said to the sample questions, each distinct answer once;
    /// empty for every other role.
    #[serde(default)]
    pub answers: Vec<SampleAnswer>,
    /// The facts that stop a lock when they are not known, because it uses
    /// them without checking `.unknown`; such as `price` or `bars["1m"]`.
    #[serde(default)]
    pub unchecked: Vec<String>,
    /// Closed bars it ran over, oldest first, at most 500.
    pub bars: u32,
    pub plots: Vec<PlotSummary>,
    /// Rings under the asked rule, one alarm per side, anywhere on the chart.
    pub rings: u32,
    /// The rings in words: `would have rung 7 times on the last 500 bars`.
    pub summary: String,
    /// The newest 100 rings, oldest first.
    pub marks: Vec<Mark>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SaveInput {
    /// A `.js` file name: letters, digits, underscores or hyphens.
    #[schemars(length(min = 4, max = 128))]
    pub name: String,
    #[schemars(length(min = 1, max = SCRIPT_MAX_BYTES))]
    pub source: String,
    pub role: ScriptRole,
    /// Write over a library file of the same name; never over a built-in.
    #[serde(default)]
    pub replace: bool,
    /// An indicator only: add it to the focused chart once saved.
    #[serde(default)]
    pub attach: bool,
    /// The tab whose engine validates it; absent for the one on screen.
    #[serde(default)]
    pub tab_id: Option<WireU64>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SaveResult {
    pub name: String,
    pub title: String,
    pub role: ScriptRole,
    /// `indicators` or `strategies`: the library it went to.
    pub library: String,
    pub attached: bool,
    /// What the sample questions showed of a lock; absent for every other role.
    #[serde(default)]
    pub summary: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnableInput {
    /// A `.js` file in the strategy library, as `script.save` named it.
    #[schemars(length(min = 4, max = 128))]
    pub script: String,
    /// True arms it; false disarms every instance of it on the tab.
    pub enabled: bool,
    #[serde(default)]
    pub tab_id: Option<WireU64>,
    /// The chart whose closed bars it judges; absent for the flow chart.
    #[serde(default)]
    pub pane_id: Option<WireU64>,
    /// The side its alerts must name; absent arms one instance per side.
    #[serde(default)]
    pub side: Option<ActionSide>,
    /// Where it may ring; absent for anywhere.
    #[serde(default)]
    pub placement: Option<Placement>,
    /// How often it may ring; absent for once per bar.
    #[serde(default)]
    pub repeat: Option<Repeat>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EnableResult {
    pub tab_id: WireU64,
    pub enabled: bool,
    /// The instances armed, one per side.
    pub armed: Vec<ScriptStrategy>,
    /// The instances disarmed, as they stood.
    pub disarmed: Vec<ScriptStrategy>,
}

/// # Errors
/// A capability is already docked.
pub fn register<H, A>(registry: &mut ActionRegistry<H, A>) -> Result<(), RegistryError>
where
    H: ScriptStrategyHost + Lend<Indicators> + ?Sized,
    A: JournalAccess,
{
    dock_call::<ApiInput, _, _>(registry)?;
    dock_call::<api::KindInput, _, _>(registry)?;
    dock_call::<CheckInput, _, _>(registry)?;
    dock_call::<SaveInput, _, _>(registry)?;
    dock_call::<EnableInput, _, _>(registry)
}

const STEPS: [&str; 4] = [
    "script.check: run the source over the chart's bars, or ask a lock() sample questions about orders; fix every error it names",
    "script.save: keep it as a .js file, role indicator, alarm or strategy",
    "script.enable: arm an alarm or strategy by file name, with its repeat rule",
    "strategy.script.list: read what is armed",
];

impl<H: ?Sized> Call<H> for ApiInput {
    type Input = Self;
    type Answer = ApiResult;

    const SPEC: CallSpec = CallSpec::traced(Spec {
        id: API_CAPABILITY_ID,
        module: SCRIPT_TOOLS_MODULE_ID,
        title: "Read the script contract",
        description: "Answers quantick.d.ts, the contract every JavaScript indicator, alarm, strategy and lock is written against (Pine's names in plain JavaScript: indicator(), input.*, close[0], plot, alert, ta.*), one template for each role over bars, and the calls that take a script from text to armed: script.check, script.save, script.enable. Version 2 answers one kind at a time, locks included. Changes nothing.",
        permissions: &["observe"],
        stale_input_safety: None,
        posture: READ,
        pagination: None,
    });

    fn run<A: JournalAccess>(
        _: Self,
        _: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<ApiResult, ControlError> {
        let role = |name| match name {
            "indicator" => ScriptRole::Indicator,
            "alarm" => ScriptRole::Alarm,
            _ => ScriptRole::Strategy,
        };
        Ok(ApiResult {
            contract: CONTRACT.to_owned(),
            templates: (TEMPLATES.iter())
                .map(|(name, source)| Template {
                    role: role(name),
                    source: (*source).to_owned(),
                })
                .collect(),
            steps: STEPS.map(str::to_owned).to_vec(),
        })
    }
}

impl<H: ScriptStrategyHost + ?Sized> Call<H> for CheckInput {
    type Input = Self;
    type Answer = CheckResult;

    const SPEC: CallSpec = CallSpec::traced(Spec {
        id: CHECK_CAPABILITY_ID,
        module: SCRIPT_TOOLS_MODULE_ID,
        title: "Check a script on the chart",
        description: "Runs a JavaScript source over the chart's last 500 closed bars without arming or saving it. Answers ok, each error as `CODE line N: what. Fix: how.`, the declared title, role and inputs, each plot's drawn count, min, max and last value, and how many times its alerts would have rung under the asked repeat rule (one alarm per side, placement anywhere), in words and as marks (close time, price, side; the newest 100). A lock() runs over no bars: it is asked sample questions with its inputs at their defaults (entry, reprice, a stop moved away or taken off; buy and sell; flat and holding; then a new order and the position's moved stop with one fact not known at a time), and answers says what it told each; a fault, such as a misspelt field, makes ok false and is in errors, and unchecked names the facts that stop it when they are not known. Also reads the source without running it and answers diagnostics: every syntax error and unknown name, with line, column, end, severity (error or warning) and message (the first 100); an error among them makes ok false and is listed first in errors. Changes nothing.",
        permissions: READ_PERMISSIONS,
        stale_input_safety: None,
        posture: READ,
        pagination: None,
    });

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<CheckResult, ControlError> {
        let repeat = input.repeat.unwrap_or_default().policy()?;
        let index = tab_index(host, input.tab_id)?;
        let tab = host.script_tab(index).ok_or_else(tab_closed)?;
        let pane = match input.pane_id {
            None => tab.panes.first(),
            Some(id) => tab.panes.iter().find(|pane| pane.id == id.get()),
        }
        .ok_or_else(|| invalid("the tab has no such chart; omit pane_id for the flow chart"))?;
        let history = script_draft::read_history(&pane.series, 0, CHECK_BARS, |_| None);
        let checked = script_draft::check(DraftInput {
            id: "check.js",
            source: &input.source,
            placement: ScriptPlacement::<DrawingId>::Anywhere,
            history: &history,
            runtime: tab.runtime,
            repeat,
        });
        let bars = u32::try_from(history.len()).unwrap_or(u32::MAX);
        let answer = match (checked, tab.runtime) {
            (Err(errors), Some(runtime)) if errors.iter().any(|error| error.code == JS_LOCK) => {
                match LockScript::load(runtime, &input.source) {
                    Ok(mut lock) => lock_checked(&mut lock),
                    Err(error) => refused(&[error.into()], 0),
                }
            }
            (Err(errors), _) => refused(&errors, bars),
            (Ok(checked), _) => {
                let price = |slot: usize| {
                    (history.iter())
                        .find(|sample| sample.close.slot == slot)
                        .map(|sample| sample.close.bar.close.normalize().to_string())
                        .unwrap_or_default()
                };
                let rings = u32::try_from(checked.markers.len()).unwrap_or(u32::MAX);
                let skip = checked.markers.len().saturating_sub(MAX_MARKS);
                CheckResult {
                    ok: true,
                    errors: Vec::new(),
                    diagnostics: Vec::new(),
                    title: Some(checked.title),
                    declared: Some(if checked.strategy {
                        ScriptRole::Strategy
                    } else {
                        ScriptRole::Indicator
                    }),
                    inputs: checked.inputs,
                    reads: Vec::new(),
                    answers: Vec::new(),
                    unchecked: Vec::new(),
                    bars,
                    plots: checked.plots.into_iter().map(PlotSummary::from).collect(),
                    rings,
                    summary: format!(
                        "would have rung {rings} time{} on the last {bars} bars",
                        if rings == 1 { "" } else { "s" }
                    ),
                    marks: (checked.markers.iter().skip(skip))
                        .map(|marker| Mark {
                            close_ms: marker.close_time,
                            price: price(marker.slot),
                            side: action_side(marker.side),
                        })
                        .collect(),
                }
            }
        };
        Ok(linted(answer, &input.source))
    }
}

/// `answer` with what reading `source` found, its errors ahead of the run's.
fn linted(mut answer: CheckResult, source: &str) -> CheckResult {
    let diagnostics = quantick_script_lint::check(source);
    let too_long = source.len() > quantick_script_lint::MAX_BYTES;
    let found: Vec<String> = (diagnostics.iter())
        .filter(|found| found.severity == Severity::Error)
        .map(|found| {
            let Diagnostic {
                line,
                column,
                message,
                ..
            } = found;
            let fix = if too_long {
                "shorten the script".to_owned()
            } else {
                format!("correct line {line}, column {column}")
            };
            format!("JS_CHECK line {line}: {message}. Fix: {fix}.")
        })
        .collect();
    answer.ok &= found.is_empty();
    answer.errors.splice(0..0, found);
    answer.diagnostics = diagnostics;
    answer
}

fn refused(errors: &[DraftDiagnostic], bars: u32) -> CheckResult {
    CheckResult {
        ok: false,
        errors: errors.iter().map(ToString::to_string).collect(),
        diagnostics: Vec::new(),
        title: None,
        declared: None,
        inputs: Vec::new(),
        reads: Vec::new(),
        answers: Vec::new(),
        unchecked: Vec::new(),
        bars,
        plots: Vec::new(),
        rings: 0,
        summary: "did not run; fix the errors first".to_owned(),
        marks: Vec::new(),
    }
}

/// A lock that loaded: what it declares, and what it says to the sample
/// questions.
fn lock_checked(lock: &mut LockScript) -> CheckResult {
    let samples = lock.ask_samples();
    let (mut answers, mut unchecked): (Vec<SampleAnswer>, Vec<String>) = Default::default();
    let mut faults: Vec<DraftDiagnostic> = Vec::new();
    let asked = samples.asked.len();
    let mut standing = (samples.asked.iter().filter(|sample| sample.standing)).peekable();
    let silent = standing.peek().is_some()
        && standing.all(|sample| matches!(sample.answer, Ok(LockAnswer::Nothing)));
    for sample in samples.asked {
        let answer = match &sample.answer {
            Ok(answer) => told(answer),
            Err(fault) => format!("fault {fault}"),
        };
        match (sample.unchecked, sample.answer) {
            (Some(fact), _) if !unchecked.contains(&fact) => unchecked.push(fact),
            (None, Err(fault)) => {
                let fault = fault.into();
                if !faults.contains(&fault) {
                    faults.push(fault);
                }
            }
            _ => {}
        }
        match answers.iter_mut().find(|said| said.answer == answer) {
            Some(said) => said.questions.push(sample.question),
            None => answers.push(SampleAnswer {
                answer,
                questions: vec![sample.question],
            }),
        }
    }
    let declared = lock.declaration();
    let title = declared.title.clone();
    let mut summary = format!("asked {asked} sample questions");
    if let [said] = answers.as_slice()
        && said.answer == NOTHING
    {
        summary += &format!(
            "; WARNING: \"{title}\" said nothing to any of them, so nothing shows that it works: a comparison may never hold, such as with a misspelt word, an answer may lack its return, or its limits may lie beyond the samples ({SAMPLE_FIGURES})"
        );
    } else if declared.standing && silent {
        summary += "; WARNING: it said nothing to any question of the kind \"standing\", so nothing shows that it can hold the entry buttons";
    }
    if samples.left > 0 {
        summary += &format!("; the last fault ended it with {} left", samples.left);
    }
    let silent_on = (declared.inputs.iter().zip(&declared.details))
        .filter(|(_, input)| input.looser.is_none())
        .map(|(spec, _)| spec.name());
    let silent_on: Vec<_> = silent_on.collect();
    if !silent_on.is_empty() {
        let names = silent_on.join(", ");
        summary += &format!(
            "; while it counts, any change of these waits as a looser one: {names}. Name looser, which a string input does not take, where one way is stricter"
        );
    }
    if !unchecked.is_empty() {
        let facts = unchecked.join(", ");
        summary += &format!("; stops when these are not known: {facts}. Check .unknown of each");
    }
    CheckResult {
        ok: faults.is_empty(),
        title: Some(title),
        declared: Some(ScriptRole::Lock),
        inputs: (declared.inputs.iter())
            .map(|spec| spec.name().to_owned())
            .collect(),
        reads: (declared.reads.iter())
            .map(|read| LockReads {
                timeframe: read.timeframe.clone(),
                bars: u32::try_from(read.bars).unwrap_or(u32::MAX),
            })
            .collect(),
        answers,
        unchecked,
        summary,
        ..refused(&faults, 0)
    }
}

/// How [`told`] writes a lock with nothing to say.
const NOTHING: &str = "nothing";

fn told(answer: &LockAnswer) -> String {
    match answer {
        LockAnswer::Nothing => NOTHING.to_owned(),
        LockAnswer::Warn(why, asks) => format!("warn: {why}{}", asked(asks.as_deref())),
        LockAnswer::Trim { quantity, reason } => format!("trim {quantity}: {reason}"),
        LockAnswer::Refuse(why, asks) => format!("refuse: {why}{}", asked(asks.as_deref())),
    }
}

fn asked(question: Option<&YesNo>) -> String {
    question.map_or_else(String::new, |asks| {
        format!(" - asks: {} (yes: {})", asks.text, asks.on_yes)
    })
}

fn action_side(side: Side) -> ActionSide {
    match side {
        Side::Buy => ActionSide::Buy,
        Side::Sell => ActionSide::Sell,
    }
}

const SAVED_TWICE: &str = "A save without replace refuses a name already taken, so a retry whose answer was lost is refused and the file stands; with replace, a retry writes the same bytes again.";

impl<H: ScriptStrategyHost + Lend<Indicators> + ?Sized> Call<H> for SaveInput {
    type Input = Self;
    type Answer = SaveResult;

    const SPEC: CallSpec = CallSpec::journaled(
        Spec {
            id: SAVE_CAPABILITY_ID,
            module: SCRIPT_TOOLS_MODULE_ID,
            title: "Save a script to the library",
            description: "Runs a JavaScript source once over the flow chart's last 500 closed bars, oldest first, then saves it as a .js file. A slow source is run on fewer of them, so a later throw shows only on the chart, or once armed; script.check runs them all. A source that does not load or throws on a bar it ran is refused as `CODE line N: what. Fix: how.`, and nothing changes. Role indicator goes to the indicator library (attach adds it to the focused chart); roles alarm and strategy go to the strategy library that script.enable arms from. Role lock goes to the strategy library too, after the sample questions of script.check: one that faults is refused, unless only over a fact a sample left out; summary names those facts and warns of a lock that said nothing to any sample. Saving a lock never watches it, and one watched under that name keeps the text it was watched with: trade.lock.script.watch takes the new one. A strategy must declare strategy(); an indicator or alarm, indicator(); a lock, lock(). A name already taken needs replace; a built-in is never written. Replacing an indicator reloads it at once on every chart running it, keeping each input value by its name; a chart where the new version throws keeps drawing the old one and says why. A name that is not .js is refused. Journaled as script.saved.",
            permissions: SCRIPT_PERMISSIONS,
            stale_input_safety: Some(SAVED_TWICE),
            posture: SCRIPT,
            pagination: None,
        },
        SAVED_EVENT_KIND,
    )
    // A replay must not write the file again.
    .untraced_by_hand();

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<SaveResult, ControlError> {
        if !is_javascript(&input.name) {
            return Err(invalid(not_javascript(&input.name)));
        }
        if input.attach && input.role != ScriptRole::Indicator {
            return Err(invalid(
                "only an indicator attaches; arm an alarm or strategy with script.enable, watch a lock with trade.lock.script.watch",
            ));
        }
        let index = tab_index(host, input.tab_id)?;
        let ScriptTab {
            library,
            runtime,
            panes,
            ..
        } = host.script_tab(index).ok_or_else(tab_closed)?;
        let folder = library.map(str::to_owned);
        let runtime = runtime.ok_or_else(|| invalid("this window runs no JavaScript"))?;
        if input.role == ScriptRole::Lock {
            return save_lock(input, folder.as_deref(), runtime);
        }
        // With no bar loaded, the declaring run is the whole check.
        let history = (panes.first())
            .map(|pane| script_draft::read_history(&pane.series, 0, CHECK_BARS, |_| None))
            .unwrap_or_default();
        let checked = script_draft::check_save(&input.source, &history, runtime)
            .map_err(|error| invalid(error.to_string()))?;
        if checked.strategy != (input.role == ScriptRole::Strategy) {
            return Err(invalid(
                "role strategy declares strategy(); roles indicator and alarm declare indicator()",
            ));
        }
        let title = checked.title;
        let library = if input.role == ScriptRole::Indicator {
            let mut indicators = Lend::<Indicators>::lend(host);
            (indicators.write_library_script(&input.name, &input.source, input.replace))
                .map_err(invalid)?;
            if input.attach {
                indicators
                    .add_library_script(&input.name)
                    .map_err(invalid)?;
            }
            "indicators"
        } else {
            let (mut scripts, _) = library_of(folder.as_deref());
            (scripts.write(&input.name, &input.source, input.replace)).map_err(invalid)?;
            "strategies"
        };
        Ok(SaveResult {
            name: input.name,
            title,
            role: input.role,
            library: library.to_owned(),
            attached: input.attach,
            summary: None,
        })
    }
}

/// Keep `input` in the strategy library in `folder` once it answered every
/// sample question. Whether one of that name is watched does not change.
fn save_lock(
    input: SaveInput,
    folder: Option<&str>,
    runtime: &'static dyn ScriptRuntime,
) -> Result<SaveResult, ControlError> {
    let mut lock = LockScript::load(runtime, &input.source)
        .map_err(|error| invalid(DraftDiagnostic::from(error).to_string()))?;
    let checked = lock_checked(&mut lock);
    if let Some((first, more)) = checked.errors.split_first() {
        return Err(invalid(if more.is_empty() {
            first.clone()
        } else {
            format!("{first} And {} more: script.check lists them.", more.len())
        }));
    }
    let (mut scripts, _) = library_of(folder);
    (scripts.write(&input.name, &input.source, input.replace)).map_err(invalid)?;
    Ok(SaveResult {
        name: input.name,
        title: lock.declaration().title.clone(),
        role: input.role,
        library: "strategies".to_owned(),
        attached: false,
        summary: Some(checked.summary),
    })
}

const ENABLED_TWICE: &str = "Each enable arms new instances, so enabling twice rings twice; disabling names the script and removes every instance of it. Read strategy.script.list, or the script.enabled events after a cursor taken before the call, before retrying one whose answer was lost.";

impl<H: ScriptStrategyHost + ?Sized> Call<H> for EnableInput {
    type Input = Self;
    type Answer = EnableResult;

    const SPEC: CallSpec = CallSpec::journaled(
        Spec {
            id: ENABLE_CAPABILITY_ID,
            module: SCRIPT_TOOLS_MODULE_ID,
            title: "Arm or disarm a script alarm",
            description: "With enabled true, arms a .js file of the strategy library as an alarm on one chart's closed bars: one instance per side unless side is given, ringing where placement allows (absent: anywhere) and as often as repeat allows (once per bar, quiet for N bars, quiet for N seconds of market time, or only once). Places no order; strategy.script.action.set switches an instance to orders. With enabled false, disarms every instance of that script on the tab. Journaled as script.enabled. Lives for the session.",
            permissions: SCRIPT_PERMISSIONS,
            stale_input_safety: Some(ENABLED_TWICE),
            posture: SCRIPT_ACTION,
            pagination: None,
        },
        ENABLED_EVENT_KIND,
    );

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<EnableResult, ControlError> {
        if !is_javascript(&input.script) {
            return Err(invalid(not_javascript(&input.script)));
        }
        let repeat = input.repeat.unwrap_or_default().policy()?;
        if !input.enabled {
            let index = tab_index(host, input.tab_id)?;
            let tab_id = host.tab_id_at(index);
            let tab = host.script_tab(index).ok_or_else(tab_closed)?;
            let ids: Vec<u64> = (tab.strategies.script_readings().iter())
                .filter(|reading| reading.script == input.script)
                .filter(|reading| {
                    input
                        .pane_id
                        .is_none_or(|pane| pane.get() == reading.pane_id)
                })
                .map(|reading| reading.id)
                .collect();
            let disarmed = (ids.into_iter())
                .filter_map(|id| tab.strategies.disarm_script(id))
                .map(|reading| strategy(&reading))
                .collect();
            return Ok(EnableResult {
                tab_id: WireU64::new(tab_id),
                enabled: false,
                armed: Vec::new(),
                disarmed,
            });
        }
        let sides = match input.side {
            Some(side) => vec![side.into_engine()],
            None => vec![Side::Buy, Side::Sell],
        };
        let placement = place_of(&input.placement.unwrap_or(Placement::Anywhere))?;
        let specs: Vec<_> = (sides.into_iter())
            .map(|side| ArmSpec {
                placement,
                repeat,
                ..ArmSpec::alarm(side)
            })
            .collect();
        let (tab_id, readings) = arm_on(
            host,
            &Arming {
                tab_id: input.tab_id,
                pane_id: input.pane_id,
                script: &input.script,
                specs: &specs,
            },
        )?;
        Ok(EnableResult {
            tab_id: WireU64::new(tab_id),
            enabled: true,
            armed: readings.iter().map(strategy).collect(),
            disarmed: Vec::new(),
        })
    }
}

/// How a client reconciles a save or an enable whose answer it lost.
pub const READBACKS: &[Readback] = &[
    journal(
        SAVE_CAPABILITY_ID,
        IdempotencyPolicy::Forbidden,
        SAVED_EVENT_KIND,
        "payload.name",
        "an event after the pre-call cursor names the file the call asked for",
        &[SAVE_ENABLE_TEST, EVERY_FORBIDDEN_TEST],
    )
    .replays(
        1,
        Expect::Stays,
        r#"{"name": "keyed.js", "source": "indicator(\"keyed\")", "role": "alarm"}"#,
    ),
    journal(
        ENABLE_CAPABILITY_ID,
        IdempotencyPolicy::Forbidden,
        ENABLED_EVENT_KIND,
        "payload.armed",
        "an event after the pre-call cursor lists the instances armed or disarmed",
        &[SAVE_ENABLE_TEST, EVERY_FORBIDDEN_TEST],
    )
    .replays(
        1,
        Expect::Stays,
        r#"{"script": "keyed.js", "enabled": false}"#,
    ),
];

#[cfg(test)]
#[path = "script_tools_tests.rs"]
pub(crate) mod tests;
