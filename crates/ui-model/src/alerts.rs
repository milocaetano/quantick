//! Alert manager and editor state. Alert rules stay in `quantick-alerts`; every
//! definition change returns to the host as the [`Invoke`] of its alert call,
//! which the shell runs as the trader's hand, every other ask as a
//! [`Request`], and the clock arrives inside the host's [`Context`].
use crate::error::ModelError;
use quantick_alerts::sound::{Cue, DEFAULT_ALARM_PLAY_SECS, DEFAULT_ALARM_SOUND};
use quantick_alerts::{
    AlertBook, AlertCommand, AlertError, AlertEvent, AlertId, AlertSpec, AlertStatus, AlertView,
    DurableDrawingRef, Expiration, ExpirationChoice, FORMAT_VERSION, Frequency, MAX_CONDITIONS,
    MarketRef, Notification, Operator, Predicate, SourceContext, TargetKind, TargetRef,
};
use quantick_control::error::ControlError;
use quantick_control_wire::alerts::DrawingSelector;
use quantick_control_handlers::alerts::invoke;
use quantick_control_wire::command::Invoke;

#[path = "alerts/requests.rs"]
pub mod requests;

/// The focused chart an alert is created for, read by the host each frame.
#[derive(Debug, Clone, PartialEq)]
pub struct Context {
    pub market: MarketRef,
    pub price: Option<f64>,
    pub utc_ms: i64,
    pub display_offset_minutes: i32,
    pub drawings: Vec<DrawingChoice>,
}
/// One drawing on the focused chart that can be an alert target.
#[derive(Debug, Clone, PartialEq)]
pub struct DrawingChoice {
    pub selector: DrawingSelector,
    pub target: Option<DurableDrawingRef>,
    pub kind: TargetKind,
    pub name: String,
}
impl Context {
    fn drawing(&self, target: &DurableDrawingRef) -> Option<&DrawingChoice> {
        (self.drawings.iter()).find(|choice| choice.target.as_ref() == Some(target))
    }
    /// What `target` is on this chart; `None` for a drawing it does not show.
    pub fn target_kind(&self, target: &TargetRef) -> Option<TargetKind> {
        match target {
            TargetRef::Value(_) => Some(TargetKind::Value),
            TargetRef::Drawing(target) => self.drawing(target).map(|choice| choice.kind),
        }
    }
    /// The name the target combo shows.
    pub fn target_name(&self, target: &TargetRef) -> String {
        match target {
            TargetRef::Value(_) => "Value".to_owned(),
            TargetRef::Drawing(target) => self.drawing(target).map_or_else(
                || format!("Drawing {} (unavailable)", target.drawing),
                |choice| choice.name.clone(),
            ),
        }
    }
}

/// The book's summary, naming drawing targets as the target combo does.
pub fn summary(spec: &AlertSpec, context: Option<&Context>) -> String {
    quantick_alerts::summary_with(&spec.conditions, spec.frequency, |target| {
        let choice = context?.drawing(target)?;
        Some((choice.name.clone(), choice.kind))
    })
}

/// A market's label, and the full source identity it shortens.
pub fn market_words(market: &MarketRef) -> (String, &str) {
    let (label, identity) = match &market.source {
        SourceContext::Live { feed } => (feed.clone(), feed),
        SourceContext::Replay { recording } => {
            let file = recording.rsplit(['/', '\\']).next().unwrap_or(recording);
            (format!("Replay · {file}"), recording)
        }
    };
    let label = format!("{label} · {} · {}", market.symbol, market.aggregation);
    (label, identity)
}

/// The lines a history row shows under its market label.
pub fn history_lines(event: &AlertEvent) -> [String; 4] {
    let market = &event.spec.market;
    let received = quantick_engine::civil::fmt_offset_minute(
        event.utc_ms,
        quantick_engine::civil::TzOffset::new(0),
    );
    [
        format!(
            "{} · {} · Price {}",
            market.symbol, market.aggregation, event.price
        ),
        format!("Received {received} UTC · {:?}", event.delivery),
        event.spec.message.clone(),
        format!(
            "Definition revision {} · Event {}",
            event.definition_revision, event.sequence
        ),
    ]
}

/// The button a row offers for its status, by label and command; an expired
/// alert offers none.
pub fn status_command(
    status: AlertStatus,
    id: AlertId,
    expected_revision: u64,
) -> Option<(&'static str, AlertCommand)> {
    Some(match status {
        AlertStatus::Paused => {
            let command = AlertCommand::Resume {
                id,
                expected_revision,
            };
            ("Resume", command)
        }
        AlertStatus::Completed => {
            let command = AlertCommand::Rearm {
                id,
                expected_revision,
            };
            ("Rearm", command)
        }
        AlertStatus::Expired => return None,
        _ => {
            let command = AlertCommand::Pause {
                id,
                expected_revision,
            };
            ("Pause", command)
        }
    })
}

/// What the surface asks of the persistent alert host.
#[derive(Debug, Default, PartialEq)]
pub struct Request {
    pub open: bool,
    pub drawing: Option<DurableDrawingRef>,
    pub resolve: Option<DrawingSelector>,
    pub locate: Option<DurableDrawingRef>,
}
impl Request {
    /// Only bring the panel up: what `alerts.open` and the menu row ask.
    pub fn opening() -> Self {
        Self {
            open: true,
            ..Self::default()
        }
    }
}
/// The host request, the definition change and the sound preview one update can raise.
#[derive(Debug, Default, PartialEq)]
pub struct Effects {
    pub request: Option<Box<Request>>,
    pub preview: Option<Cue>,
    pub invoke: Option<Invoke>,
}
impl Effects {
    fn request(request: Request) -> Self {
        Self {
            request: Some(Box::new(request)),
            ..Self::default()
        }
    }
    fn command(command: AlertCommand) -> Self {
        Self {
            invoke: Some(invoke(command)),
            ..Self::default()
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Subview {
    #[default]
    Conditions,
    Message,
    Notifications,
}

/// The alert being created or edited; the view edits a copy and hands it back.
#[derive(Debug, Clone, PartialEq)]
pub struct Draft {
    pub spec: AlertSpec,
    pub revision: Option<u64>,
    pub context: Context,
    pub subview: Subview,
    pub resolving: Option<(usize, DrawingSelector)>,
    pub expiration_error: Option<String>,
    pub waiting: bool,
    pub confirming_delete: bool,
    pub focus_name: bool,
    pub expiration_choice: usize,
    pub custom_expiry: i64,
    pub custom_date: String,
    pub custom_hour: u32,
    pub custom_minute: u32,
}

impl Draft {
    /// Whether Submit may send: a valid spec, nothing in flight, no bad expiry.
    pub fn can_submit(&self, book: &AlertBook) -> bool {
        book.validate(&self.spec).is_ok()
            && !self.waiting
            && self.resolving.is_none()
            && self.expiration_error.is_none()
    }
    /// A new value condition at the chart's price, up to [`MAX_CONDITIONS`].
    pub fn add_condition(&mut self) {
        if self.spec.conditions.len() < MAX_CONDITIONS {
            let target = TargetRef::Value(self.context.price.unwrap_or(0.0));
            (self.spec.conditions).push(Predicate {
                operator: Operator::Crossing,
                target,
            });
        }
    }
    /// Condition `index` compares against the chart's price again, keeping
    /// its operator only when a value target takes it.
    pub fn retarget_value(&mut self, index: usize) {
        let price = self.context.price.unwrap_or(0.0);
        if let Some(predicate) = self.spec.conditions.get_mut(index) {
            predicate.target = TargetRef::Value(price);
            predicate.operator =
                quantick_alerts::operators::for_target(predicate.operator, TargetKind::Value);
        }
    }
    /// Settles the expiration picker after a frame. A Custom date is read on
    /// every frame; the book resolves the choice only when `changed` says the
    /// choice or a Custom field moved, on the context's clock and offset.
    pub fn settle_expiration(&mut self, book: &AlertBook, changed: bool) {
        if self.expiration_choice == CUSTOM_EXPIRATION {
            let tz = quantick_engine::civil::TzOffset::new(self.context.display_offset_minutes);
            let Some(date) = quantick_engine::civil::parse_iso_date(&self.custom_date) else {
                self.expiration_error = Some(INVALID_CUSTOM_DATE.into());
                return;
            };
            self.custom_expiry = date.start_ms(tz)
                + i64::from(self.custom_hour) * 3_600_000
                + i64::from(self.custom_minute) * 60_000;
        }
        if changed {
            let choice = choice_of(self.expiration_choice, self.custom_expiry);
            let (now, offset) = (self.context.utc_ms, self.context.display_offset_minutes);
            match book.resolve_expiration(choice, now, offset) {
                Ok(expiration) => {
                    self.spec.expiration = expiration;
                    self.expiration_error = None;
                }
                Err(issue) => self.expiration_error = Some(issue.words()),
            }
        }
    }
}

/// A removal the manager list is asking about: the alerts it showed when
/// asked, each at its revision.
#[derive(Debug, Clone, PartialEq)]
pub enum Removal {
    Row(AlertId, u64),
    Listed(Vec<(AlertId, u64)>),
    All(Vec<(AlertId, u64)>),
}

#[derive(Debug, Default)]
pub struct State {
    open: bool,
    pending_drawing: Option<Option<DurableDrawingRef>>,
    pending_fixture: Option<Subview>,
    draft: Option<Draft>,
    history: bool,
    search: String,
    newest_first: bool,
    current_asset: bool,
    /// The list shows only the alerts on this drawing.
    on_drawing: Option<DurableDrawingRef>,
    /// The saved alert the pending drawing request opens instead of a new one.
    pending_edit: Option<Box<AlertView>>,
    removal: Option<Removal>,
    error: Option<String>,
}
impl State {
    pub fn is_open(&self) -> bool {
        self.open
    }
    pub fn is_editing(&self) -> bool {
        self.open && (self.draft.is_some() || self.pending_drawing.is_some())
    }
    pub fn has_pending_drawing(&self) -> bool {
        self.pending_drawing.is_some()
    }
    pub fn pending_fixture(&self) -> Option<Subview> {
        self.pending_fixture
    }
    pub fn draft(&self) -> Option<&Draft> {
        self.draft.as_ref()
    }
    pub fn history(&self) -> bool {
        self.history
    }
    pub fn search(&self) -> &str {
        &self.search
    }
    pub fn newest_first(&self) -> bool {
        self.newest_first
    }
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
    pub fn current_asset(&self) -> bool {
        self.current_asset
    }
    pub fn lists_one_drawing(&self) -> bool {
        self.on_drawing.is_some()
    }
    pub fn removal(&self) -> Option<&Removal> {
        self.removal.as_ref()
    }
    /// The definitions the list shows, in its order: the one drawing it is
    /// limited to, the search, then the asset filter on the focused chart's
    /// symbol, which shows none without a chart.
    pub fn listed(&self, mut views: Vec<AlertView>, symbol: Option<&str>) -> Vec<AlertView> {
        let needle = self.search.to_lowercase();
        views.retain(|view| {
            let market = &view.spec.market.symbol;
            (self.on_drawing.as_ref()).is_none_or(|target| view.spec.uses_drawing(target))
                && (!self.current_asset || Some(market.as_str()) == symbol)
                && (view.spec.name.to_lowercase().contains(&needle)
                    || market.to_lowercase().contains(&needle))
        });
        if self.newest_first {
            views.reverse();
        }
        views
    }
}

#[derive(Debug)]
pub enum Intent {
    /// A host request: open, or open on a drawing. Commands, resolves and
    /// locates belong to the host and are refused here.
    Apply(Box<Request>),
    OpenDrawing(Option<DurableDrawingRef>),
    /// Open the editor on the one alert a drawing has.
    EditOnDrawing(DurableDrawingRef, Box<AlertView>),
    /// Open the list limited to one drawing's alerts.
    ListDrawing(DurableDrawingRef),
    ShowEveryDrawing,
    /// The manager's Close.
    Close,
    /// The editor window's title-bar close. The draft goes with it unless
    /// `keep_draft`: storage failed and the window says it is retained.
    CloseEditor {
        keep_draft: bool,
    },
    /// Another dock tab took the right edge, or the rail bell was pressed on the
    /// open list; an editor keeps it open.
    CloseManager,
    /// Escape with no popup open: confirmation, then draft, then manager.
    Escape,
    /// The pending drawing request meets this frame's context, if any.
    ConsumePending(Option<Box<Context>>),
    Create {
        context: Box<Context>,
        target: Option<DurableDrawingRef>,
    },
    EditExisting {
        spec: Box<AlertSpec>,
        revision: u64,
        context: Option<Box<Context>>,
    },
    /// The capture fixture: open, on an editor subview or the history.
    Fixture {
        subview: Option<Subview>,
        history: bool,
    },
    /// The fixture's draft, once its context is ready.
    FixtureReady(Box<Context>),
    Edit(Box<Draft>),
    Cancel,
    ShowHistory(bool),
    Search(String),
    NewestFirst(bool),
    /// Show the focused chart's symbol only, or every asset.
    CurrentAsset(bool),
    AskRemoval(Removal),
    KeepRemoval,
    ConfirmRemoval,
    Command(Box<AlertCommand>),
    Submit,
    ConfirmDelete,
    Resolve {
        index: usize,
        selector: DrawingSelector,
    },
    Locate(DurableDrawingRef),
    Preview(Cue),
    SettleCommand(Result<(), ModelError>),
    SettleTarget(Result<DurableDrawingRef, ModelError>),
}

pub struct Model;
impl crate::Model for Model {
    type State = State;
    type Intent = Intent;
    type Effects = Effects;
    fn update(state: &mut State, intent: Intent) -> Effects {
        // A new view of the list withdraws its question.
        if matches!(
            intent,
            Intent::Close
                | Intent::CloseManager
                | Intent::EditExisting { .. }
                | Intent::ShowHistory(_)
                | Intent::Search(_)
                | Intent::NewestFirst(_)
                | Intent::CurrentAsset(_)
                | Intent::ListDrawing(_)
                | Intent::ShowEveryDrawing
        ) {
            state.removal = None;
        }
        match intent {
            Intent::Apply(request) => {
                if request.resolve.is_some() || request.locate.is_some() {
                    settle_command(state, Err(ModelError::host(format!("{:?}", AlertError::Unavailable))));
                } else {
                    state.open |= request.open;
                    if request.open {
                        state.on_drawing = None;
                    }
                    if let Some(target) = request.drawing {
                        open_drawing(state, Some(target));
                    }
                }
            }
            Intent::OpenDrawing(target) => open_drawing(state, target),
            Intent::EditOnDrawing(target, view) => {
                open_drawing(state, Some(target));
                state.pending_edit = Some(view);
            }
            Intent::ListDrawing(target) => {
                state.open = true;
                state.draft = None;
                state.pending_drawing = None;
                state.error = None;
                state.history = false;
                state.search.clear();
                state.current_asset = false;
                state.on_drawing = Some(target);
            }
            Intent::ShowEveryDrawing => state.on_drawing = None,
            Intent::Close => state.open = false,
            Intent::CloseEditor { keep_draft: true } => state.open = false,
            Intent::CloseEditor { keep_draft: false } => {
                state.draft = None;
                state.error = None;
            }
            Intent::CloseManager => {
                if !state.is_editing() {
                    state.open = false;
                }
            }
            Intent::Escape => match &mut state.draft {
                Some(draft) if draft.confirming_delete => draft.confirming_delete = false,
                Some(_) => state.draft = None,
                None => state.open = false,
            },
            Intent::ConsumePending(context) => {
                if let Some(target) = state.pending_drawing.take() {
                    match (context, state.pending_edit.take()) {
                        (Some(context), Some(view)) => {
                            state.draft = Some(existing(view.spec, view.revision, Some(*context)));
                            state.error = None;
                        }
                        (Some(context), None) => create(state, &context, target),
                        (None, _) => {
                            state.error = Some("Open a chart before creating an alert.".into());
                        }
                    }
                }
            }
            Intent::Create { context, target } => create(state, &context, target),
            Intent::EditExisting {
                spec,
                revision,
                context,
            } => state.draft = Some(existing(*spec, revision, context.map(|c| *c))),
            Intent::Fixture { subview, history } => {
                state.open = true;
                state.pending_fixture = subview;
                state.history = history;
            }
            Intent::FixtureReady(context) => {
                if let Some(subview) = state.pending_fixture.take() {
                    create(state, &context, None);
                    if let Some(draft) = &mut state.draft {
                        draft.subview = subview;
                    }
                }
            }
            Intent::Edit(draft) => {
                if state.draft.is_some() {
                    state.draft = Some(*draft);
                }
            }
            Intent::Cancel => {
                state.draft = None;
                state.error = None;
            }
            Intent::ShowHistory(history) => state.history = history,
            Intent::Search(search) => state.search = search,
            Intent::NewestFirst(newest) => state.newest_first = newest,
            Intent::CurrentAsset(current) => state.current_asset = current,
            Intent::AskRemoval(removal) => state.removal = Some(removal),
            Intent::KeepRemoval => state.removal = None,
            Intent::ConfirmRemoval => {
                if let Some(removal) = state.removal.take() {
                    return Effects::command(match removal {
                        Removal::Row(id, expected_revision) => AlertCommand::Delete {
                            id,
                            expected_revision,
                        },
                        Removal::Listed(named) | Removal::All(named) => {
                            AlertCommand::DeleteMany(named)
                        }
                    });
                }
            }
            Intent::Command(command) => return Effects::command(*command),
            Intent::Submit => {
                if let Some(draft) = &mut state.draft {
                    let command = draft.revision.map_or_else(
                        || AlertCommand::Create(draft.spec.clone()),
                        |expected_revision| AlertCommand::Edit {
                            expected_revision,
                            spec: draft.spec.clone(),
                        },
                    );
                    draft.waiting = true;
                    return Effects::command(command);
                }
            }
            Intent::ConfirmDelete => {
                if let Some(draft) = &mut state.draft
                    && let Some(expected_revision) = draft.revision
                {
                    draft.waiting = true;
                    return Effects::command(AlertCommand::Delete {
                        id: draft.spec.id,
                        expected_revision,
                    });
                }
            }
            Intent::Resolve { index, selector } => {
                if let Some(draft) = &mut state.draft {
                    draft.resolving = Some((index, selector));
                    return Effects::request(Request {
                        resolve: Some(selector),
                        ..Request::default()
                    });
                }
            }
            Intent::Locate(target) => {
                return Effects::request(Request {
                    locate: Some(target),
                    ..Request::default()
                });
            }
            Intent::Preview(cue) => {
                return Effects {
                    preview: Some(cue),
                    ..Effects::default()
                };
            }
            Intent::SettleCommand(outcome) => settle_command(state, outcome),
            Intent::SettleTarget(outcome) => settle_target(state, outcome),
        }
        if !state.open {
            state.on_drawing = None;
        }
        Effects::default()
    }
}

fn open_drawing(state: &mut State, target: Option<DurableDrawingRef>) {
    state.open = true;
    state.pending_drawing = Some(target);
    state.pending_edit = None;
}

fn settle_command(state: &mut State, outcome: Result<(), ModelError>) {
    match outcome {
        Ok(()) => {
            state.draft = None;
            state.error = None;
        }
        Err(error) => {
            state.error = Some(error.to_string());
            if let Some(draft) = &mut state.draft {
                draft.waiting = false;
            }
        }
    }
}

fn settle_target(state: &mut State, outcome: Result<DurableDrawingRef, ModelError>) {
    let Some(draft) = &mut state.draft else {
        return;
    };
    let Some((index, selector)) = draft.resolving.take() else {
        return;
    };
    match outcome {
        Ok(target) => {
            if let Some(choice) =
                (draft.context.drawings.iter_mut()).find(|choice| choice.selector == selector)
            {
                choice.target = Some(target.clone());
                draft.spec.conditions[index].operator = quantick_alerts::operators::for_target(
                    draft.spec.conditions[index].operator,
                    choice.kind,
                );
            }
            draft.spec.conditions[index].target = TargetRef::Drawing(target);
            state.error = None;
        }
        Err(error) => state.error = Some(error.to_string()),
    }
}

fn create(state: &mut State, context: &Context, target: Option<DurableDrawingRef>) {
    let kind = target
        .as_ref()
        .and_then(|target| {
            (context.drawings.iter()).find(|choice| choice.target.as_ref() == Some(target))
        })
        .map_or(TargetKind::Value, |choice| choice.kind);
    let operator = quantick_alerts::operators::for_target(Operator::Crossing, kind);
    state.draft = Some(Draft {
        spec: AlertSpec {
            version: FORMAT_VERSION,
            id: AlertId(0),
            name: format!("{} price alert", context.market.symbol),
            market: context.market.clone(),
            conditions: vec![Predicate {
                operator,
                target: target.map_or(
                    TargetRef::Value(context.price.unwrap_or(0.0)),
                    TargetRef::Drawing,
                ),
            }],
            frequency: Frequency::Once,
            expiration: Expiration::Never,
            message: String::new(),
            notification: Notification {
                popup: false,
                toast: true,
                sound: Some(DEFAULT_ALARM_SOUND.to_owned()),
                sound_seconds: Some(DEFAULT_ALARM_PLAY_SECS),
            },
        },
        revision: None,
        context: context.clone(),
        subview: Subview::Conditions,
        resolving: None,
        expiration_error: None,
        waiting: false,
        confirming_delete: false,
        focus_name: true,
        expiration_choice: 0,
        custom_expiry: context.utc_ms,
        custom_date: quantick_engine::civil::CivilDate::from_ms(
            context.utc_ms,
            quantick_engine::civil::TzOffset::new(context.display_offset_minutes),
        )
        .iso(),
        custom_hour: 23,
        custom_minute: 59,
    });
    state.error = None;
}

/// The expiration picker's rows, indexed by [`Draft::expiration_choice`].
pub const EXPIRATION_LABELS: [&str; 5] = [
    "Never",
    "End of day",
    "One week",
    "One calendar month",
    "Custom",
];
/// The picker row whose date, hour and minute the trader types.
pub const CUSTOM_EXPIRATION: usize = 4;
pub const INVALID_CUSTOM_DATE: &str = "Enter a valid date as YYYY-MM-DD.";

/// The book's choice for picker row `index`; [`existing`] maps back.
fn choice_of(index: usize, custom_utc_ms: i64) -> ExpirationChoice {
    match index {
        0 => ExpirationChoice::Never,
        1 => ExpirationChoice::EndOfDay,
        2 => ExpirationChoice::Week,
        3 => ExpirationChoice::CalendarMonth,
        _ => ExpirationChoice::Custom {
            utc_ms: custom_utc_ms,
        },
    }
}

/// A saved alert opened for editing.
fn existing(spec: AlertSpec, revision: u64, context: Option<Context>) -> Draft {
    let mut context = context.unwrap_or_else(|| Context {
        market: spec.market.clone(),
        price: None,
        utc_ms: 0,
        display_offset_minutes: 0,
        drawings: Vec::new(),
    });
    if context.market != spec.market {
        context.drawings.clear();
        context.price = None;
        context.market = spec.market.clone();
    }
    let (expiration_choice, custom_expiry) = match spec.expiration {
        Expiration::Never => (0, context.utc_ms),
        Expiration::At {
            utc_ms,
            display_offset_minutes,
        } => {
            context.display_offset_minutes = display_offset_minutes;
            (CUSTOM_EXPIRATION, utc_ms)
        }
    };
    let tz = quantick_engine::civil::TzOffset::new(context.display_offset_minutes);
    let (_, _, _, hour, minute, _) = quantick_engine::civil::civil_utc(
        custom_expiry.saturating_add(i64::from(context.display_offset_minutes) * 60_000),
    );
    let custom_date = quantick_engine::civil::CivilDate::from_ms(custom_expiry, tz).iso();
    Draft {
        spec,
        revision: Some(revision),
        context,
        subview: Subview::Conditions,
        resolving: None,
        expiration_error: None,
        waiting: false,
        confirming_delete: false,
        focus_name: true,
        expiration_choice,
        custom_expiry,
        custom_date,
        custom_hour: hour as u32,
        custom_minute: minute as u32,
    }
}

/// Catalog-owner operations use the same intents as the native view.
impl<V, E> crate::Adapter<Model, V, E> {
    pub fn is_open(&self) -> bool {
        self.model_state.is_open()
    }
    pub fn is_editing(&self) -> bool {
        self.model_state.is_editing()
    }
    pub fn close_manager(&mut self) {
        self.update(Intent::CloseManager);
    }
    /// The rail bell: closes the list it finds open, as a rail tab does. `true`
    /// asks the host to open a closed one.
    pub fn press_bell(&mut self) -> bool {
        let opens = !self.is_open();
        if !opens {
            self.close_manager();
        }
        opens
    }
    pub fn open_drawing(&mut self, target: Option<DurableDrawingRef>) {
        self.update(Intent::OpenDrawing(target));
    }
    /// Settle the editor with the answer its command got.
    pub fn settle_call(&mut self, answer: Result<serde_json::Value, ControlError>) {
        let outcome = answer.map(drop).map_err(|error| ModelError::host(error.message));
        self.update(Intent::SettleCommand(outcome));
    }
    pub fn settle_target(&mut self, outcome: Result<DurableDrawingRef, ModelError>) {
        self.update(Intent::SettleTarget(outcome));
    }
}

#[cfg(test)]
#[path = "alerts/tests.rs"]
mod tests;
