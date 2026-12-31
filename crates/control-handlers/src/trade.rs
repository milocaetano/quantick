//! The `trade.*` action family: placing, bracketing and cancelling an
//! order, and flattening or reversing the position, as named calls rather
//! than only as chart gestures.
//!
//! `CLAUDE.md`'s *operable without a hand* rule, applied to the one class of
//! capability that had no registry entry at all. Everything the chart's
//! order-entry gestures do now also exists as an action with an actor in its
//! signature, so a hotkey, a test, a control trace and — when the trader
//! decides so — an authorized operator all arrive at the same handler.
//!
//! # Why nothing can invoke these remotely yet
//!
//! Every action here sits behind its own effect and its own permission,
//! ceilinged at a `trader` profile that **nothing hands out**: the access
//! panel does not offer the scope and `configured_profile` never returns
//! that profile, so no connection can reach one. (The ceiling itself is not
//! the gate — a permission with no ceiling is not even representable.) Not
//! an oversight:
//! `annotate`'s own description promises it "never [affects] a position", so
//! a trade cannot borrow it, and inventing a profile that may trade is a
//! decision about a real account rather than a detail of this change. Until
//! such a profile exists the gateway refuses these before dispatch, exactly
//! as it refuses any capability outside a connection's ceiling — while the
//! in-process operator (a hotkey, the harness hooks, a deterministic test)
//! reaches them normally.
//!
//! The orders themselves are still simulated, and every surface still says
//! `SIM`. What is real here is the *shape*: when a broker implements
//! `quantick_trading::TradingVenue`, these actions reach it unchanged, and
//! the permission that guards them is already carved out.
//!
//! The family reaches the desk through the window's [`PaperOwner`], lent as
//! [`Paper`] by the one blanket over the window's
//! [`WorkspaceLender`](crate::lend::WorkspaceLender), so the window names no
//! paper impl: the active tab's paper desk as [`TradeDesk`] — the account,
//! the ruler and the one `execute` the tab's own buttons trade through — and
//! the persistence a ticket edit makes. The trade rules (armed bracket, risk
//! lock, ruler) and each call's input and answer are the tab's, in
//! `quantick_session::paper`; what is here is decoding, refusals and the
//! journal.

pub use quantick_control_host::authority::CAPABILITY_VERSION;
pub use quantick_control_host::authority::{TRADE_MODULE_ID, TRADE_PERMISSION_ID};

use quantick_control::{
    envelope::ActorContext,
    error::{ControlError, codes},
    registry::{EffectPersistence, IdempotencyPolicy, RegistryError},
};
use quantick_control_host::actions::{ActionRegistry, ReplayTrace};
use quantick_control_host::authority::{Posture, Spec, TRADE_EFFECT_ID, TRANSIENT};
use quantick_engine::civil::TzOffset;
use quantick_operability::{Mapping, Source, UiBehaviour};
use quantick_paper::account::ExitChoice;
use quantick_paper::desk::MarkTarget;
use quantick_paper::plugin_api::notices::Reply;
/// The ledger pick a [`PaperOwner`] takes, named where its hosts import it.
pub use quantick_paper::report::chart_trades::{ChartPick, PickRefusal};
use quantick_paper::report::ledger_state::{LedgerView, LedgerViewChange};
use quantick_paper::report::session_edit::{
    JournalEdit, JournalEditOutcome, JournalScope, SessionEditError,
};
use quantick_paper::{PaperAccount, PaperError, format::PositionSummary, risk_sizing::RiskState};
use quantick_session::lock_notices::LockNotices;
use quantick_session::lock_watch::counting::StandingAnswer;
use quantick_session::paper::{
    BRACKET_EVENT_KIND, BracketInput, CANCEL_EVENT_KIND, CancelInput, FLATTEN_EVENT_KIND,
    FlattenInput, PLACE_EVENT_KIND, PlaceInput, PluginMarks, REVERSE_EVENT_KIND, ReverseInput,
    SharedChange, TabPaper, TradeCommand, TradeOutcome, TradeRefusal, TradeResult,
};
use quantick_trading::{Order, TradeOrigin, VenueEvent};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::borrow::BorrowMut;
use std::ops::DerefMut;

use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec, dock_call};
use crate::invalid;
use crate::lend::{Family, Lend};
use quantick_control::registry::IdempotencyPolicy::{Forbidden, Optional};
use quantick_control_wire::command::{CommandId, Invoke};
use quantick_control_wire::readback::{Readback, TRADE_UNREACHABLE_TEST, journal, snapshot};
use quantick_control_wire::session::PAPER_SCOPE_ID;

pub const PLACE_CAPABILITY_ID: &str = "trade.order.place";

pub const BRACKET_CAPABILITY_ID: &str = "trade.order.bracket";

/// What the two shaping calls journal under. They place nothing, so an
/// order-placed event would put a phantom order in the trail the constants
/// above exist to keep honest.
pub const TICKET_EVENT_KIND: &str = "trade.ticket.changed";

pub const SELECT_STRATEGY_CAPABILITY_ID: &str = "trade.strategy.select";

pub const SET_RULER_CAPABILITY_ID: &str = "trade.ruler.set";

pub const SET_RISK_CAPABILITY_ID: &str = "trade.risk.set";

pub const SET_INSTRUMENT_MONEY_CAPABILITY_ID: &str = "trade.instrument.set_money";

pub const CANCEL_CAPABILITY_ID: &str = "trade.order.cancel";

/// The two one-shot position calls.
pub const FLATTEN_CAPABILITY_ID: &str = "trade.position.flatten";

pub const REVERSE_CAPABILITY_ID: &str = "trade.position.reverse";

pub const PLACE_COMMAND: CommandId<PlaceInput> = CommandId::new(PLACE_CAPABILITY_ID);
pub const FLATTEN_COMMAND: CommandId<FlattenInput> = CommandId::new(FLATTEN_CAPABILITY_ID);
pub const REVERSE_COMMAND: CommandId<ReverseInput> = CommandId::new(REVERSE_CAPABILITY_ID);

/// BUY or SELL as the toolbar and Shift+B or Shift+S press it: a market
/// order the ticket sizes.
#[must_use]
pub fn market_by_ticket(side: quantick_engine::Side) -> Invoke {
    let input = PlaceInput {
        side: side.into(),
        kind: ActionEntryKind::Market,
        quantity: None,
        price: None,
        stop_loss: None,
        take_profit: None,
    };
    Invoke::new(PLACE_COMMAND, &input)
}

/// Shift+R and the toolbar's Reverse.
#[must_use]
pub fn reverse() -> Invoke {
    Invoke::new(REVERSE_COMMAND, &ReverseInput {})
}

/// Shift+F.
#[must_use]
pub fn flatten() -> Invoke {
    Invoke::new(FLATTEN_COMMAND, &FlattenInput {})
}

/// The order vocabulary the trade calls state, from its owner.
pub use quantick_trading::{ActionEntryKind, ActionSide};

/// The refusal every action gives when there is no chart to trade on.
///
/// A window with no tab is not a state this application reaches, and the
/// point of answering rather than indexing is that the control plane must
/// not be the thing that discovers otherwise by taking a live session down.
pub fn no_chart_open() -> ControlError {
    ControlError::known(
        codes::CAPABILITY_UNAVAILABLE,
        "this window has no chart open",
        true,
    )
}

/// The trade family's posture — one place for it, so a fourth action cannot
/// quietly ship a gentler one.
pub const TRADE: Posture = Posture {
    effect: TRADE_EFFECT_ID,
    // Placing the same order twice places two orders. There is no key
    // that could make that safe to retry, so the policy says so rather
    // than offering one that does not hold.
    idempotency: IdempotencyPolicy::Forbidden,
    // An order dies with the session, like every simulated position.
    persistence: EffectPersistence::Transient,
    // Cancelling is not `destructive` in this registry's sense, and the
    // first attempt at it here said so wrongly. Destructive means the
    // trader's *work* is gone — a drawing, a layout, an annotation —
    // and the registry answers that by demanding an expected revision,
    // which this tier's envelopes forbid outright
    // (`ObserverContract::prepare`), so the guard could never have run.
    // A working order is an instruction, re-issuable in one call, and
    // removing one only ever reduces exposure: that is exactly what
    // `risk_reducing` is for, and it is the honest flag.
    destructive: false,
    ..TRANSIENT
};

/// [`TRADE`], for a call that only ever reduces exposure.
pub const RISK_REDUCING: Posture = Posture {
    risk_reducing: true,
    ..TRADE
};

/// [`TRADE`], retryable because the call states the whole outcome: asking
/// for the route in force, or an action already set, changes nothing.
pub(crate) const RETRYABLE: Posture = Posture {
    idempotency: IdempotencyPolicy::Optional,
    ..TRADE
};

/// A ticket call's posture: the family's, with the two fields that are
/// simply not true of it corrected.
///
/// Placing an order is transient, forbidden to retry and answers with the
/// order it made. Choosing a ladder or moving the ruler is none of those: it
/// rewrites the paper-state sidecar and fans out to every tab, so it is
/// durable; setting the same value twice leaves the same value, so it is
/// idempotent; and it places nothing.
const TICKET: Posture = Posture {
    persistence: EffectPersistence::Durable,
    idempotency: IdempotencyPolicy::Optional,
    ..TRADE
};

/// Which named exit ladder the ticket arms next.
#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SelectStrategyInput {
    /// The exit plan's name, exactly as `observe.session.paper` reports it.
    /// Omitted or null selects Manual: the typed stop and target.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// True selects None: neither stop nor target. Takes no name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub no_exits: Option<bool>,
}

/// How far the ruler walks the projected bracket from an aimed entry.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetRulerInput {
    /// Distance in ticks, the same on both sides. Zero puts the ruler away
    /// and leaves the next order bare.
    pub ticks: u32,
}

/// What one trade may lose, and whether an entry over it is refused.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetRiskInput {
    /// `off` leaves the size to whoever types it; `amount` reads `amount`;
    /// `percent` reads `percent` against the capital declared for the
    /// instrument's own currency.
    pub basis: String,
    /// The fixed amount one trade may lose, as a decimal string.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amount: Option<String>,
    /// The share of declared capital one trade may lose.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub percent: Option<String>,
    /// Declare the capital for `currency`. Both or neither: a capital with
    /// no currency has nothing to be keyed by, and nothing here converts
    /// between currencies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capital: Option<String>,
    /// The currency `capital` is in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub currency: Option<String>,
    /// Retired: any value is refused. The trading lock's mode decides
    /// whether an entry over the risk per trade is refused, set with
    /// `trade.lock.set`. Kept so the published schema still reads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lock: Option<bool>,
}

/// What one point of an instrument is worth, and its smallest tradable size.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetInstrumentMoneyInput {
    /// The symbol to declare for. Left out, the chart's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbol: Option<String>,
    /// What one point of price is worth per unit held, as a decimal string.
    /// Given with either of the other two missing, the declaration is
    /// cleared instead — which returns the instrument to "nothing here knows
    /// what a point is worth".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub point_value: Option<String>,
    /// The smallest tradable increment of quantity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_step: Option<String>,
    /// The currency the point value is in. Never converted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub currency: Option<String>,
}

/// The report half of a desk: the performance report and the Trades ledger.
/// Their window state is the host's (the app keeps an egui adapter beside the
/// account), so the host answers these; every trade call is [`TradeDesk`]'s.
pub trait DeskReport {
    /// Install a validated report through the same model transition as the context menu.
    fn show_report(&mut self, report: quantick_paper::report::scope::PreparedReport);
    /// Restore the ordinary report for the chart symbol.
    fn reset_report(&mut self);
    fn report_change(
        &mut self,
        change: Option<quantick_paper::report::snapshot::ReportChange>,
        tz: TzOffset,
    ) -> quantick_paper::report::snapshot::ReportReadout;
    /// Which closed-trade row the trader selected in the ledger.
    fn selected_trade_index(&self) -> Option<usize>;
    /// Apply `change` to the desk's Trades ledger — an empty one only reads —
    /// and answer what it shows and whether that moved.
    fn ledger_view(&mut self, change: &LedgerViewChange) -> (LedgerView, bool);
}

/// The account a tab's paper trades on, when that account keeps the report's
/// state: the host's own account, never a desk that reaches one, so the
/// answer below cannot recurse.
pub trait ReportingAccount: DeskReport {}

/// Any host that dereferences to the tab's paper ([`TabPaper`]) answers its
/// report through the account it trades on.
impl<D, A> DeskReport for D
where
    D: DerefMut<Target = TabPaper<A>>,
    A: ReportingAccount,
{
    fn show_report(&mut self, report: quantick_paper::report::scope::PreparedReport) {
        self.account_mut().show_report(report);
    }
    fn reset_report(&mut self) {
        self.account_mut().reset_report();
    }
    fn report_change(
        &mut self,
        change: Option<quantick_paper::report::snapshot::ReportChange>,
        tz: TzOffset,
    ) -> quantick_paper::report::snapshot::ReportReadout {
        self.account_mut().report_change(change, tz)
    }
    fn selected_trade_index(&self) -> Option<usize> {
        self.account().selected_trade_index()
    }
    fn ledger_view(&mut self, change: &LedgerViewChange) -> (LedgerView, bool) {
        self.account_mut().ledger_view(change)
    }
}

/// The active tab's paper desk as a trade action reaches it: the account the
/// orders rest in, the ruler that shapes one order, and the bracket the
/// ticket has armed.
///
/// Answered once, below: any host that dereferences to the tab's paper
/// ([`TabPaper`]) and answers its [`DeskReport`] is a desk, so a new trade
/// call is one method here and never a forwarder in the host. The account is
/// owned (`'static`): only there does `&self` outlive what `TabPaper` lends.
pub trait TradeDesk: DeskReport {
    /// The simulated account.
    fn account(&self) -> &PaperAccount;
    /// The simulated account, to place into.
    fn account_mut(&mut self) -> &mut PaperAccount;
    /// How many ticks the ruler is set to.
    fn ruler_ticks(&self) -> u32;
    /// Set the ruler to `ticks`.
    fn set_ruler_ticks(&mut self, ticks: u32);
    /// Run one trade command exactly as the tab's own surfaces run it:
    /// `quantick_session::paper::TabPaper::execute`, the trader's own hand.
    fn execute(&mut self, command: TradeCommand) -> TradeOutcome {
        self.execute_as(command, TradeOrigin::Trader)
    }
    /// [`Self::execute`] on behalf of `origin`:
    /// `quantick_session::paper::TabPaper::execute_as`.
    fn execute_as(&mut self, command: TradeCommand, origin: TradeOrigin) -> TradeOutcome;
    /// The resting orders.
    fn working_orders(&self) -> &[Order];
    /// The risk sizing's state and whether it blocks an entry, asked once.
    fn risk_report(&self) -> (RiskState, bool);
    /// The open position, as the desk's own surfaces summarise it.
    fn position_summary(&self) -> Option<PositionSummary>;
    /// What each counting lock script says stands against any entry:
    /// `quantick_session::paper::TabPaper::scripts_standing`.
    fn scripts_standing(&self) -> Vec<(String, Option<StandingAnswer>)>;
    /// Where the trading lock's price-axis marks stand:
    /// `quantick_session::paper::TabPaper::lock_marks`.
    fn lock_marks(&self) -> Option<quantick_paper::trading_lock::LockMarks>;
    /// The marks plugins put on the desk's price axis.
    fn plugin_marks(&mut self) -> &mut PluginMarks;
    fn take_mark_clicks(&mut self) -> Vec<MarkTarget>;
    /// What a lock script says and asks on the chart:
    /// `quantick_session::paper::TabPaper::lock_notices`.
    fn lock_notices(&self) -> &LockNotices;
    /// Answer its question: `quantick_session::paper::TabPaper::answer_lock_question`.
    fn answer_lock_question(&mut self, id: &str, reply: Reply) -> Result<(), PaperError>;
}

impl<D, A> TradeDesk for D
where
    D: DeskReport + DerefMut<Target = TabPaper<A>>,
    A: BorrowMut<PaperAccount> + 'static,
{
    fn account(&self) -> &PaperAccount {
        (**self).account().borrow()
    }
    fn account_mut(&mut self) -> &mut PaperAccount {
        (**self).account_mut().borrow_mut()
    }
    fn ruler_ticks(&self) -> u32 {
        (**self).ruler_ticks()
    }
    fn set_ruler_ticks(&mut self, ticks: u32) {
        (**self).set_ruler_ticks(ticks);
    }
    fn execute_as(&mut self, command: TradeCommand, origin: TradeOrigin) -> TradeOutcome {
        (**self).execute_as(command, origin)
    }
    fn working_orders(&self) -> &[Order] {
        (**self).working_orders()
    }
    fn risk_report(&self) -> (RiskState, bool) {
        (**self).risk_report()
    }
    fn position_summary(&self) -> Option<PositionSummary> {
        (**self).position_summary()
    }
    fn scripts_standing(&self) -> Vec<(String, Option<StandingAnswer>)> {
        (**self).scripts_standing()
    }
    fn lock_marks(&self) -> Option<quantick_paper::trading_lock::LockMarks> {
        (**self).lock_marks()
    }
    fn plugin_marks(&mut self) -> &mut PluginMarks {
        &mut self.plugin_marks
    }
    fn take_mark_clicks(&mut self) -> Vec<MarkTarget> {
        std::mem::take(&mut self.desk.gesture.marks.clicked)
    }
    fn lock_notices(&self) -> &LockNotices {
        (**self).lock_notices()
    }
    fn answer_lock_question(&mut self, id: &str, reply: Reply) -> Result<(), PaperError> {
        (**self).answer_lock_question(id, reply)
    }
}

/// The workspace's paper trading as the trade, P&L and journal calls reach
/// it: the active tab's desk, the settings a ticket edit persists, the route
/// orders take, and the trades journal every tab writes into.
pub trait PaperOwner {
    /// The active tab's desk, `None` when no chart is open.
    fn active_desk(&self) -> Option<&dyn TradeDesk>;
    /// The active tab's desk, to act on.
    fn active_desk_mut(&mut self) -> Option<&mut dyn TradeDesk>;
    /// Persist the active desk's copy of one shared setting and fan it out
    /// to every tab.
    fn persist(&mut self, change: SharedChange);
    /// The trades folder and every file a tab is still journaling to.
    fn journal_scope(&self) -> JournalScope;
    /// The display timezone the ledger stamps civil days and labels with.
    fn journal_timezone(&self) -> TzOffset;
    /// Apply one edit exactly as the ledger's gesture does, and have every
    /// open ledger and report re-read the folder.
    fn edit_journal(&mut self, edit: &JournalEdit) -> Result<JournalEditOutcome, SessionEditError>;
    /// Pick a row of the active tab's Trades ledger, or with `None` clear
    /// the pick, through the transition a row click takes
    /// (`quantick_ui_model::paper_report::State::pick`), and centre the flow
    /// chart as the click does. Answers whether it centred.
    ///
    /// # Errors
    ///
    /// The ledger holds no such row, or this host keeps no ledger.
    fn pick_ledger_trade(&mut self, _pick: Option<ChartPick<'_>>) -> Result<bool, PickRefusal> {
        Err(PickRefusal::NoLedger)
    }
    /// Where orders go: the route session joined with the tabs it routes
    /// for, `None` where the host keeps no route. The three calls below are
    /// answered through it.
    fn route_call(&mut self) -> Option<quantick_paper::route::RouteCall<'_>> {
        None
    }
    /// Where orders go and the account list, as the Trading panel shows
    /// them; `None` where the host keeps no route.
    fn account_route(&mut self) -> Option<crate::trade_account::AccountRouteResult> {
        let read = self.route_call()?.read();
        Some(crate::trade_account::route_result(&read))
    }
    /// Ask the route for what `request` names.
    ///
    /// # Errors
    ///
    /// The route's refusal.
    fn request_route(
        &mut self,
        request: quantick_paper::route::RouteRequest,
    ) -> Result<(), quantick_paper::route::Refusal> {
        self.route_call()
            .ok_or(quantick_paper::route::Refusal::BrokerOff)?
            .request(request)
    }
    /// Write the trade journal to a new CSV under the journal home and answer
    /// its path and trade count; the window's clock names the file.
    ///
    /// # Errors
    ///
    /// No chart open, the panel's export still running, nothing to export, or
    /// the write failing.
    fn export_journal(
        &mut self,
    ) -> Result<(std::path::PathBuf, usize), crate::session_journal_export::ExportRefusal> {
        Err(crate::session_journal_export::ExportRefusal::NoChart)
    }
    /// Why an order from `actor` is refused on the route in force, if it is.
    fn broker_write_block(
        &mut self,
        actor: quantick_paper::route::Actor,
    ) -> Option<quantick_paper::route::Refusal> {
        self.route_call()?.write_block(actor)
    }
}

/// The paper family: the trade, P&L, Trades ledger and journal export calls
/// borrow the window's [`PaperOwner`] for their length.
pub struct Paper;

impl Family for Paper {
    type Lent<'a> = Box<dyn PaperOwner + 'a>;
}

/// Lent calls that are themselves the owner convert as they are.
impl<'a, T: PaperOwner + 'a> From<T> for Box<dyn PaperOwner + 'a> {
    fn from(owner: T) -> Self {
        Box::new(owner)
    }
}

/// The active desk's answer to `events`, whatever the call was.
fn answer(paper: &dyn PaperOwner, events: &[VenueEvent]) -> Result<TradeResult, ControlError> {
    let desk = paper.active_desk().ok_or_else(no_chart_open)?;
    Ok(TradeResult::of(desk.account(), desk.ruler_ticks(), events))
}

/// The journal payload: what was asked and what the venue answered, from the
/// encoded [`TradeResult`].
///
/// Every ticket and order call records it, accepted or refused by the venue,
/// and the actor rides in the event rather than beside it. An order placed by
/// an operator that looked exactly like one the trader placed would be the
/// authorship half of the honesty contract quietly dropped — and a refusal is
/// worth recording too, since "the agent tried to buy here and was told no"
/// is precisely the line a trader reviewing a session wants to find.
fn entry(asked: Value, answer: &Value) -> Value {
    json!({
        "asked": asked,
        "accepted": answer["accepted"],
        "rejected_because": answer["rejected_because"],
        "order_id": answer["order_id"],
        "simulated": true,
    })
}

/// Run `command` on the active desk and refuse what the tab refused.
fn run(
    paper: &mut dyn PaperOwner,
    actor: &ActorContext,
    command: TradeCommand,
) -> Result<TradeResult, ControlError> {
    // A broker order from anyone but the trader's hand is the config's to
    // allow; refused before it reaches the desk.
    crate::trade_account::write_allowed(paper, actor)?;
    let outcome = paper
        .active_desk_mut()
        .ok_or_else(no_chart_open)?
        .execute_as(command, crate::trade_account::origin_of(actor));
    if let Some(refusal) = outcome.refusal {
        return Err(match refusal {
            TradeRefusal::Paused(gate) => paused_error(&gate),
            TradeRefusal::Ticket(sentence) => ControlError::invalid_request(sentence),
            TradeRefusal::Locked(refusal) => crate::trade_lock::locked_error(&refusal),
        });
    }
    answer(paper, &outcome.events)
}

/// An entry refused while the chart is out of sync with its feed. Nothing
/// was sent, so the same call is safe to retry once it catches up; the
/// details name the reading, as the `health` scope's `trade_gate` does.
fn paused_error(gate: &quantick_sources::sync::Desync) -> ControlError {
    let code = quantick_control::error::codes::CAPABILITY_UNAVAILABLE;
    let mut error = ControlError::known(code, gate.sentence(), true);
    error.context.details = Some(json!({
        "trade_gate": gate.reading.word(),
        "link": gate.link.word(),
        "latency_ms": gate.latency_ms,
        "tape_age_ms": gate.tape_age_ms,
    }));
    error.context.next_steps = vec![format!(
        "retry once the chart catches up, or call {} first",
        quantick_control_wire::recovery::RECONNECT_CAPABILITY_ID
    )];
    error
}

/// Every order and position call runs the command its input states where a
/// click runs it.
fn order<C, H: Lend<Paper> + ?Sized>(
    call: C,
    host: &mut H,
    actor: &ActorContext,
) -> Result<TradeResult, ControlError>
where
    TradeCommand: TryFrom<C, Error = quantick_session::error::SessionError>,
{
    let command = TradeCommand::try_from(call).map_err(invalid)?;
    run(&mut *host.lend(), actor, command)
}

/// Place a simulated order, over [`PlaceInput`]: a local marker, since the wire
/// input's crate is not this one (the orphan rule; the marker keeps a `Call` move legal).
pub struct PlaceOrder;

impl<H: Lend<Paper> + ?Sized> Call<H> for PlaceOrder {
    type Input = PlaceInput;
    type Answer = TradeResult;

    const SPEC: CallSpec = CallSpec {
        spec: Spec {
            id: PLACE_CAPABILITY_ID,
            module: TRADE_MODULE_ID,
            title: "Place a simulated order",
            description: "Places one market, limit or stop order on the charted symbol, optionally with the protective stop and target that arm when it fills. The kind is stated, never inferred from where the market happens to be - a kind that cannot rest at the given price is refused with the reason, in the venue's own words.",
            permissions: &[TRADE_PERMISSION_ID],
            stale_input_safety: Some(
                "Every price is judged against the market at the moment the order lands, not at the moment it was written: a limit that would fill at once, or a stop that would trigger at once, is refused with the reason. A caller working from a stale chart can therefore place an order at a level that has gone stale, but never one the venue would not have accepted from a caller reading the live tape.",
            ),
            posture: TRADE,
            pagination: None,
        },
        event: Some(PLACE_EVENT_KIND),
        replay: ReplayTrace::AgentsOnly,
    };

    fn run<A: JournalAccess>(
        input: PlaceInput,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<TradeResult, ControlError> {
        order(input, host, cx.actor)
    }

    fn entry(asked: Value, answer: &Value) -> Value {
        entry(asked, answer)
    }
}

/// Attach a bracket to a working order, over [`BracketInput`]: a local marker, since the wire
/// input's crate is not this one (the orphan rule; the marker keeps a `Call` move legal).
pub struct AttachBracket;

impl<H: Lend<Paper> + ?Sized> Call<H> for AttachBracket {
    type Input = BracketInput;
    type Answer = TradeResult;

    const SPEC: CallSpec = CallSpec {
        spec: Spec {
            id: BRACKET_CAPABILITY_ID,
            module: TRADE_MODULE_ID,
            title: "Set a working order's protective prices",
            description: "Replaces the stop and target riding a working order, which arm the moment it fills. Both legs are replaced wholesale: an absent leg is a cleared leg, exactly as dragging one off the chart clears it. The levels are judged against the order's own resting price, not the market.",
            permissions: &[TRADE_PERMISSION_ID],
            stale_input_safety: Some(
                "The order is named by id, and ids are never reused. A stale caller amends the order it meant or nothing at all - an id that has since filled or been cancelled is reported as unknown rather than resolved to whatever is working now.",
            ),
            posture: TRADE,
            pagination: None,
        },
        event: Some(BRACKET_EVENT_KIND),
        replay: ReplayTrace::Recorded,
    };

    fn run<A: JournalAccess>(
        input: BracketInput,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<TradeResult, ControlError> {
        order(input, host, cx.actor)
    }

    fn entry(asked: Value, answer: &Value) -> Value {
        entry(asked, answer)
    }
}

/// Cancel a working order, over [`CancelInput`]: a local marker, since the wire
/// input's crate is not this one (the orphan rule; the marker keeps a `Call` move legal).
pub struct CancelOrder;

impl<H: Lend<Paper> + ?Sized> Call<H> for CancelOrder {
    type Input = CancelInput;
    type Answer = TradeResult;

    const SPEC: CallSpec = CallSpec {
        spec: Spec {
            id: CANCEL_CAPABILITY_ID,
            module: TRADE_MODULE_ID,
            title: "Cancel a working order",
            description: "Removes one working order without trading. Risk-reducing: it can only ever take exposure off, never add any. Re-placing the same order afterwards is a new order at the back of the queue.",
            permissions: &[TRADE_PERMISSION_ID],
            stale_input_safety: Some(
                "The order is named by id, and ids are never reused, so a stale cancel removes the order it meant or reports that there is no such order. It can never cancel a different one that happens to be working now.",
            ),
            posture: RISK_REDUCING,
            pagination: None,
        },
        event: Some(CANCEL_EVENT_KIND),
        replay: ReplayTrace::Recorded,
    };

    fn run<A: JournalAccess>(
        input: CancelInput,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<TradeResult, ControlError> {
        order(input, host, cx.actor)
    }

    fn entry(asked: Value, answer: &Value) -> Value {
        entry(asked, answer)
    }
}

/// Flatten the position, over [`FlattenInput`]: a local marker, since the wire
/// input's crate is not this one (the orphan rule; the marker keeps a `Call` move legal).
pub struct FlattenPosition;

impl<H: Lend<Paper> + ?Sized> Call<H> for FlattenPosition {
    type Input = FlattenInput;
    type Answer = TradeResult;

    const SPEC: CallSpec = CallSpec {
        spec: Spec {
            id: FLATTEN_CAPABILITY_ID,
            module: TRADE_MODULE_ID,
            title: "Go flat: close the position and cancel every working order",
            description: "Exits the open position at the next print and removes every working order, in one call, so the account is never half-flat between two calls. Risk-reducing: it only ever takes exposure off. Flat with nothing working, it changes nothing. On a broker, while an earlier close got no answer, the first call closes only what that close does not cover and says in `note` what still waits, or is not accepted, with the reason, when it covers everything; a second call within 10 seconds of that answer sends one more close for the rest, and if both fill the other side opens. A close sent by anyone in between is warned of once more.",
            permissions: &[TRADE_PERMISSION_ID],
            stale_input_safety: Some(
                "Names no order and no size: it flattens whatever the account holds when it lands, so a caller working from a stale read still ends flat.",
            ),
            posture: RISK_REDUCING,
            pagination: None,
        },
        event: Some(FLATTEN_EVENT_KIND),
        replay: ReplayTrace::AgentsOnly,
    };

    fn run<A: JournalAccess>(
        input: FlattenInput,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<TradeResult, ControlError> {
        order(input, host, cx.actor)
    }

    fn entry(asked: Value, answer: &Value) -> Value {
        entry(asked, answer)
    }
}

/// Reverse the position, over [`ReverseInput`]: a local marker, since the wire
/// input's crate is not this one (the orphan rule; the marker keeps a `Call` move legal).
pub struct ReversePosition;

impl<H: Lend<Paper> + ?Sized> Call<H> for ReversePosition {
    type Input = ReverseInput;
    type Answer = TradeResult;

    const SPEC: CallSpec = CallSpec {
        spec: Spec {
            id: REVERSE_CAPABILITY_ID,
            module: TRADE_MODULE_ID,
            title: "Reverse the simulated position",
            description: "Flips the open position in one market order for twice its size, protected by the ticket's offsets for the new side. The opening leg is measured by the risk per trade like any entry and refused with its sentence. Refused while flat: there is nothing to reverse. On a broker, while an earlier close got no answer, the first call sends nothing and says why; a second call within 10 seconds of that answer sends the order, and if the earlier close fills too the position ends larger on the other side.",
            permissions: &[TRADE_PERMISSION_ID],
            stale_input_safety: Some(
                "The size is the account's at the moment the call lands, never a size the caller read earlier. Not safe to retry once accepted: a second reversal flips the position back.",
            ),
            posture: TRADE,
            pagination: None,
        },
        event: Some(REVERSE_EVENT_KIND),
        replay: ReplayTrace::AgentsOnly,
    };

    fn run<A: JournalAccess>(
        input: ReverseInput,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<TradeResult, ControlError> {
        order(input, host, cx.actor)
    }

    fn entry(asked: Value, answer: &Value) -> Value {
        entry(asked, answer)
    }
}

/// Edit the active desk's ticket with `edit`, persist `change` when it
/// names one, and answer what the desk now shows.
fn ticket<H: Lend<Paper> + ?Sized>(
    host: &mut H,
    change: Option<SharedChange>,
    edit: impl FnOnce(&mut dyn TradeDesk) -> Result<(), ControlError>,
) -> Result<TradeResult, ControlError> {
    let mut owner = host.lend();
    let paper = &mut *owner;
    edit(paper.active_desk_mut().ok_or_else(no_chart_open)?)?;
    if let Some(change) = change {
        paper.persist(change);
    }
    answer(paper, &[])
}

impl<H: Lend<Paper> + ?Sized> Call<H> for SelectStrategyInput {
    type Input = Self;
    type Answer = TradeResult;

    const SPEC: CallSpec = CallSpec {
        spec: Spec {
            id: SELECT_STRATEGY_CAPABILITY_ID,
            module: TRADE_MODULE_ID,
            title: "Choose the ticket's exit plan",
            description: "Sets which exit plan the next order rests with: a saved one by name, Manual, or None with no_exits. Changes no order that already exists and never touches an open position; the same call the ticket's own selector makes.",
            permissions: &[TRADE_PERMISSION_ID],
            stale_input_safety: Some(
                "The call names the exit plan it selected and answers with the one that is now set, so a caller working from a stale read can see that it chose something else. It changes nothing that is already working.",
            ),
            posture: TICKET,
            pagination: None,
        },
        event: Some(TICKET_EVENT_KIND),
        replay: ReplayTrace::Recorded,
    };

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        _cx: &mut CallCx<'_, A>,
    ) -> Result<TradeResult, ControlError> {
        ticket(host, Some(SharedChange::OrderStrategies), |desk| {
            let strategies = desk.account().order_strategies().to_vec();
            let no_exits = input.no_exits == Some(true);
            if no_exits && input.name.is_some() {
                return Err(ControlError::invalid_request(
                    "name an exit plan or set no_exits, not both",
                ));
            }
            if let Some(name) = input.name.as_deref()
                && !strategies.iter().any(|strategy| strategy.name == name)
            {
                return Err(ControlError::invalid_request(format!(
                    "no exit plan is named `{name}`"
                )));
            }
            let account = desk.account_mut();
            account.set_order_strategies(strategies, input.name.as_deref());
            if no_exits {
                account.choose_exit(ExitChoice::None);
            }
            Ok(())
        })
    }

    fn entry(asked: Value, answer: &Value) -> Value {
        entry(asked, answer)
    }
}

impl<H: Lend<Paper> + ?Sized> Call<H> for SetRulerInput {
    type Input = Self;
    type Answer = TradeResult;

    const SPEC: CallSpec = CallSpec {
        spec: Spec {
            id: SET_RULER_CAPABILITY_ID,
            module: TRADE_MODULE_ID,
            title: "Set the aim's ruler distance",
            description: "Walks the projected stop and target out from an aimed entry, the same distance on both sides, in ticks of the instrument. Zero puts the ruler away. Shapes what the next order would carry rather than changing one that exists - the read a trader takes before committing.",
            permissions: &[TRADE_PERMISSION_ID],
            stale_input_safety: Some(
                "The call answers with where the ruler actually landed, clamped to what the wheel itself can reach, so a caller that asked for more can see what it got. It changes nothing that is already working.",
            ),
            posture: TICKET,
            pagination: None,
        },
        event: Some(TICKET_EVENT_KIND),
        replay: ReplayTrace::Recorded,
    };

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        _cx: &mut CallCx<'_, A>,
    ) -> Result<TradeResult, ControlError> {
        ticket(host, None, |desk| {
            desk.set_ruler_ticks(input.ticks);
            Ok(())
        })
    }

    fn entry(asked: Value, answer: &Value) -> Value {
        entry(asked, answer)
    }
}

impl<H: Lend<Paper> + ?Sized> Call<H> for SetRiskInput {
    type Input = Self;
    type Answer = TradeResult;

    const SPEC: CallSpec = CallSpec {
        spec: Spec {
            id: SET_RISK_CAPABILITY_ID,
            module: TRADE_MODULE_ID,
            title: "Set the risk per trade",
            description: "Says what one trade may lose - a fixed amount, or a share of the capital declared for the instrument's currency - an entry whose stop risks more than that is refused while the trading lock's mode is refuse, and only warned while it is warn (trade.lock.set sets it; a `lock` field here is refused) - in refuse mode an entry on an instrument trading in another currency than a fixed amount's is refused too, since nothing here converts. An agent may only tighten it: moving the basis off the one in force, raising the amount or percent in force, stamping the amount with another currency, or raising or clearing the capital a percent risk is sized on is refused as control.permission_denied for anyone but the trader. Shapes the size the next order would carry; changes no order that exists and never touches an open position.",
            permissions: &[TRADE_PERMISSION_ID],
            stale_input_safety: Some(
                "The call answers with the risk that is now set and with what it makes of the entry the ticket is holding, including the reason when it can name no size, so a caller sees the same sentence the trader is reading. It changes nothing that is already working.",
            ),
            posture: TICKET,
            pagination: None,
        },
        event: Some(TICKET_EVENT_KIND),
        replay: ReplayTrace::Recorded,
    };

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<TradeResult, ControlError> {
        let edit = crate::ticket_money::risk_edit(&input)?;
        let actor = crate::trade_account::actor_of(cx.actor);
        ticket(host, Some(SharedChange::RiskSettings), |desk| {
            (desk.account_mut().apply_risk_edit(edit, actor)).map_err(|refusal| {
                ControlError::known(codes::PERMISSION_DENIED, refusal.to_string(), false)
            })
        })
    }

    fn entry(asked: Value, answer: &Value) -> Value {
        entry(asked, answer)
    }
}

impl<H: Lend<Paper> + ?Sized> Call<H> for SetInstrumentMoneyInput {
    type Input = Self;
    type Answer = TradeResult;

    const SPEC: CallSpec = CallSpec {
        spec: Spec {
            id: SET_INSTRUMENT_MONEY_CAPABILITY_ID,
            module: TRADE_MODULE_ID,
            title: "Declare what an instrument's point is worth",
            description: "Records what one point of price is worth per unit held, the smallest tradable size, and the currency - the three facts no feed reports and nothing here derives, without which risk sizing has nothing to size against. Leaving any of them out clears the declaration rather than half-setting it. An agent may raise what a point is worth but never shrink the risk an entry measures: its lower point value, another currency, or a cleared declaration that leaves less behind is refused with permission_denied and changes nothing; the trader's own declaration is never judged.",
            permissions: &[TRADE_PERMISSION_ID],
            stale_input_safety: Some(
                "The call answers with what the ticket now makes of the entry it is holding, so a caller can see the instrument turn from unknown into sized. It changes nothing that is already working, and it never converts between currencies.",
            ),
            posture: TICKET,
            pagination: None,
        },
        event: Some(TICKET_EVENT_KIND),
        replay: ReplayTrace::Recorded,
    };

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<TradeResult, ControlError> {
        let actor = crate::trade_account::actor_of(cx.actor);
        ticket(host, Some(SharedChange::RiskSettings), |desk| {
            crate::ticket_money::declare_money(desk.account_mut(), &input, actor)
        })
    }

    fn entry(asked: Value, answer: &Value) -> Value {
        entry(asked, answer)
    }
}

/// Dock the family. One call from the window's action registry, nothing
/// else opens.
pub fn register<H, A>(registry: &mut ActionRegistry<H, A>) -> Result<(), RegistryError>
where
    H: Lend<Paper> + ?Sized,
    A: JournalAccess,
{
    dock_call::<SelectStrategyInput, _, _>(registry)?;
    dock_call::<SetRulerInput, _, _>(registry)?;
    dock_call::<SetRiskInput, _, _>(registry)?;
    dock_call::<SetInstrumentMoneyInput, _, _>(registry)?;
    dock_call::<PlaceOrder, _, _>(registry)?;
    dock_call::<AttachBracket, _, _>(registry)?;
    dock_call::<CancelOrder, _, _>(registry)?;
    dock_call::<FlattenPosition, _, _>(registry)?;
    dock_call::<ReversePosition, _, _>(registry)?;
    crate::trade_account::register(registry)?;
    crate::session_journal_export::register(registry)?;
    crate::trade_lock::register(registry)
}

/// How a client reconciles an interrupted call on the paper ticket.
///
/// `retry_matrix` joins every family's rows into one table; a row belongs
/// here, beside the capability it reconciles.
pub const READBACKS: &[Readback] = &[
    journal(
        "trade.instrument.set_money",
        Optional,
        TICKET_EVENT_KIND,
        "payload.asked",
        "an event after the pre-call cursor carries the caller's input as `asked`",
        &[TRADE_UNREACHABLE_TEST],
    ),
    snapshot(
        "trade.order.bracket",
        Forbidden,
        PAPER_SCOPE_ID,
        "tabs[].working_orders[].stop_loss",
        "the named order carries the stop and target asked for",
        &[TRADE_UNREACHABLE_TEST],
    ),
    snapshot(
        "trade.order.cancel",
        Forbidden,
        PAPER_SCOPE_ID,
        "tabs[].working_orders[].order_id",
        "the named order is no longer working",
        &[TRADE_UNREACHABLE_TEST],
    ),
    snapshot(
        "trade.order.place",
        Forbidden,
        PAPER_SCOPE_ID,
        "tabs[].working_orders[].order_id",
        "an order the pre-call reading lacked is working, or a position opened",
        &[TRADE_UNREACHABLE_TEST],
    ),
    snapshot(
        "trade.position.flatten",
        Forbidden,
        PAPER_SCOPE_ID,
        "tabs[].position",
        "no position is open and `working_order_count` is zero",
        &[TRADE_UNREACHABLE_TEST],
    ),
    snapshot(
        "trade.position.reverse",
        Forbidden,
        PAPER_SCOPE_ID,
        "tabs[].position.side",
        "the position's side is the opposite of the pre-call reading",
        &[TRADE_UNREACHABLE_TEST],
    ),
    snapshot(
        "trade.risk.set",
        Optional,
        PAPER_SCOPE_ID,
        "tabs[].risk_state",
        "the ticket's risk state follows the basis asked for",
        &[TRADE_UNREACHABLE_TEST],
    ),
    snapshot(
        "trade.ruler.set",
        Optional,
        PAPER_SCOPE_ID,
        "tabs[].ruler_ticks",
        "the ruler stands at the distance the call answered with",
        &[TRADE_UNREACHABLE_TEST],
    ),
    snapshot(
        "trade.strategy.select",
        Optional,
        PAPER_SCOPE_ID,
        "tabs[].armed_strategy",
        "the ticket is armed with the strategy asked for",
        &[TRADE_UNREACHABLE_TEST],
    ),
];

/// The UI behaviours these calls perform, joined into the matrix by the manifest row.
pub const BEHAVIOURS: &[UiBehaviour] = &[
    UiBehaviour {
        id: "trade.market.buy",
        title: "Buy at market, simulated",
        keys: &[
            (Source::ToolbarAction, "PaperBuy"),
            (Source::Hotkey, "PAPER_BUY_SHORTCUT"),
        ],
        mapping: Mapping::Capabilities(&["trade.order.place"]),
    },
    UiBehaviour {
        id: "trade.market.sell",
        title: "Sell at market, simulated",
        keys: &[
            (Source::ToolbarAction, "PaperSell"),
            (Source::Hotkey, "PAPER_SELL_SHORTCUT"),
        ],
        mapping: Mapping::Capabilities(&["trade.order.place"]),
    },
    UiBehaviour {
        id: "trade.position.flatten",
        title: "Close the position and cancel every working order",
        keys: &[(Source::Hotkey, "PAPER_FLATTEN_SHORTCUT")],
        mapping: Mapping::Capabilities(&["trade.position.flatten"]),
    },
    UiBehaviour {
        id: "trade.position.reverse",
        title: "Reverse the simulated position",
        keys: &[
            (Source::Hotkey, "PAPER_REVERSE_SHORTCUT"),
            (Source::ToolbarAction, "PaperReverse"),
        ],
        mapping: Mapping::Capabilities(&["trade.position.reverse"]),
    },
];

#[cfg(test)]
#[path = "trade_tests.rs"]
mod trade_tests;
