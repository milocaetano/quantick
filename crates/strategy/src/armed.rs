//! The armed instance: one strategy attached to one region, at most one
//! live operation at a time.
//!
//! The state machine is the safety story. An instance fires only when its
//! trigger, its region, its side and a flat account all agree on the same
//! closed bar; after firing it follows its one operation through fill and
//! closure before it may fire again — and by default ([`Rearm::OneShot`])
//! it does not fire again at all until a human re-arms it. Every way an
//! instance stops watching the market is a named [`DisarmReason`] shown on
//! the chart, never a silent halt.

use quantick_engine::{Bar, Side};
use quantick_trading::{Bracket, OrderId, RejectReason};
use rust_decimal::Decimal;

use crate::placement::{Placement, Reach};
use crate::signal_action::PriceBracket;
use crate::trigger::{ClosedBars, Signal, Trigger};

#[path = "armed_firing.rs"]
mod firing;
#[path = "armed_lifecycle.rs"]
mod lifecycle;

/// What the instance does after its operation closes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rearm {
    /// One shot per arming: the operation closes and the instance is done
    /// until a human re-arms it. The default, and the over-fire guard.
    OneShot,
    /// Re-arm automatically: while the drawing lives and the region is
    /// active, every qualifying bar on a flat account may fire.
    Auto,
}

/// What the instance does when the trigger bar cuts *through* the region —
/// same side, region active, and a body ([`crate::Region::body_cut`]) that opened
/// on the region's side of the edge the trade leaves by and closed beyond
/// it. Closing inside still fires at market; closing beyond the *opposite*
/// edge, or beyond an edge the body never crossed, never fires at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BreakPolicy {
    /// Hold fire, exactly as before this option existed. The default.
    #[default]
    Ignore,
    /// Rest a limit at the cut edge — the price the tape must revisit to
    /// retest the region — bracketed off the trigger bar like the market
    /// entry would have been, and cancelled if the tape reaches the bar's
    /// projected take profit before returning. With no take-profit leg
    /// there is no target to reach, so the order rests until it fills or
    /// the instance disarms.
    RetestLimit,
}

/// The preset half of an instance: everything a strategy bank row stores.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StrategyParams {
    /// The side this instance hunts. A sell instance ignores buy-side force
    /// bars entirely — the trigger is side-agnostic, the *instance* is not.
    pub side: Side,
    pub quantity: Decimal,
    /// Take profit = reference + `tp_mult` × projection, in the trade's
    /// favour. Zero or negative means "no take profit leg".
    pub tp_mult: Decimal,
    /// Stop loss = reference − `sl_mult` × projection, against the trade.
    /// Zero or negative means "no stop leg".
    pub sl_mult: Decimal,
    /// Fixed distances from the entry in place of the two multiples; `None`
    /// projects the legs off the signal as above.
    pub bracket: Option<PriceBracket>,
    pub rearm: Rearm,
    /// What a region-cutting trigger bar does. See [`BreakPolicy`].
    pub on_break: BreakPolicy,
    /// Whether this instance trades or only watches. See [`Execution`].
    pub execution: Execution,
}

/// What an instance does when its setup happens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Execution {
    /// Place the order, exactly as before this option existed. The default.
    #[default]
    Paper,
    /// Watch and judge, and place nothing — ever. The instance still runs
    /// its ruler, still tests the region, and still reports the
    /// opportunity, so a [signal alarm](crate::SignalAlarm) riding it
    /// speaks on every setup; it simply never emits a command.
    ///
    /// This is for the trader whose hands are on another platform. The
    /// simulated position such a trader does not intend to take is not
    /// harmless bookkeeping: it occupies the account, and the flat gate
    /// would then hold the *next* opportunity — silencing exactly what
    /// they armed the instance to be told about.
    AlarmOnly,
}

/// Where a qualifying bar puts the entry — the shape of an opportunity,
/// with no account and no order in it yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opportunity {
    /// The body closed inside the region: a market entry.
    Market,
    /// The body cut through the region and finished beyond `edge`, which
    /// the retest limit rests on.
    Retest { edge: Decimal },
}

/// Why an instance stopped watching the market.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisarmReason {
    /// A human disarmed it from the drawing's menu.
    User,
    /// A replay seek or session reset rebuilt the past; judgements made on
    /// the old series do not carry.
    TimelineReset,
    /// The bar spec changed, and with it what the body average measures.
    BarSpecChanged,
    /// The tab moved to another market; the region belongs to the old one.
    MarketChanged,
    /// The simulator refused the entry; the reason is the curriculum.
    EntryRejected(RejectReason),
    /// The pending entry was swept away (a manual flatten or cancel-all)
    /// before it filled. A human overruled the bot; the bot does not insist.
    EntryCancelled,
    /// A promised protective leg was dropped at fill time (the market
    /// outran the level between the trigger close and the fill). The
    /// instance closed the position at the next print — the exit the leg
    /// would have taken, executed late — and stopped, because an operation
    /// that lost its protection mid-flight is not the operation that was
    /// armed.
    ProtectionDropped,
    /// The retest limit was cancelled by its own cancel-at level: the tape
    /// reached the trigger bar's projected target before returning to the
    /// region edge. The move completed without the retest — no trade
    /// happened, and a one-shot instance stops and says so rather than
    /// pretending an operation ran.
    TargetBeforeRetest,
    /// The retest limit stood down at its own fill moment because a
    /// position was open — a human traded while the order rested, and a
    /// bot never trades against an open manual position. No fill, no
    /// trade; the badge says why the opportunity was declined.
    AccountOccupied,
}

impl DisarmReason {
    /// Whether the disarm named a *rebuilt series* — a timeline reset, a
    /// bar-spec change, a market switch. Re-arming after one resets the
    /// trigger's window (an average blending two tapes judges with a ruler
    /// no chart shows), and the consumer re-warms it from its own series.
    /// One list, shared by the kernel's [`ArmedStrategy::rearm`] and the
    /// chart's re-warm, so a new series-changing reason cannot reset the
    /// ruler while silently skipping the re-warm.
    #[must_use]
    pub fn resets_series(&self) -> bool {
        matches!(
            self,
            Self::TimelineReset | Self::BarSpecChanged | Self::MarketChanged
        )
    }

    /// Short badge label; the full story goes in tooltips.
    #[must_use]
    pub fn label(&self) -> &'static str {
        match self {
            Self::User => "disarmed",
            Self::TimelineReset => "timeline reset",
            Self::BarSpecChanged => "bar spec changed",
            Self::MarketChanged => "market changed",
            Self::EntryRejected(_) => "entry rejected",
            Self::EntryCancelled => "entry cancelled",
            Self::ProtectionDropped => "protection dropped — closed",
            Self::TargetBeforeRetest => "target hit before retest",
            Self::AccountOccupied => "stood down — account busy",
        }
    }
}

/// Where an instance stands. See the crate docs for the full walk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArmedState {
    /// Watching every closed bar for the trigger + region + flat gate.
    Armed,
    /// Entry command emitted; waiting for the tape to answer. `order_id`
    /// is filled in when the simulator acknowledges placement.
    Fired {
        order_id: Option<OrderId>,
        /// `true` when the entry is a resting retest limit at the region
        /// edge (which may wait a long time and cancel itself at the
        /// target) rather than a market order meeting the next print.
        /// Badges narrate the difference; the machine walks the same path.
        retest: bool,
    },
    /// The entry filled; the operation is live until the account is flat
    /// again (its bracket, a manual close — the instance does not care
    /// which hand closes it).
    InPosition,
    /// A one-shot instance completed its operation.
    Done,
    Disarmed {
        reason: DisarmReason,
    },
}

/// Does this signal belong to this instance at all — right side, live
/// region? The first half of the opportunity test.
///
/// Split from [`entry_geometry`] rather than fused with it because the
/// order path has to consult the account *between* the two halves: a busy
/// account holds an order that the geometry would otherwise have placed.
/// The alarm runs the two halves back to back, and both surfaces read the
/// same two functions — there is no second copy of either to drift.
fn signal_is_ours(
    params: &StrategyParams,
    region_active: bool,
    signal: &Signal,
) -> Result<(), &'static str> {
    if signal.side != params.side {
        return Err("opposite side");
    }
    if !region_active {
        return Err("region not active on this bar");
    }
    Ok(())
}

/// Where this bar's body puts the entry, or the named reason there is no
/// entry to put. The second half of the opportunity test.
///
/// The geometry is the bar's own body against the instance's
/// [`Placement`] — open to close, wicks ignored — because that is what
/// "the force bar cut the region" means to the trader reading the chart.
/// A signal's `reference` keeps its separate job: the price the bracket
/// projects from.
///
/// Each arm is complete on its own, policy included, so that a new
/// [`Reach`] or a third [`BreakPolicy`] cannot fall through into a
/// neighbour's outcome and rest a real order by accident. Every refusal
/// names the gate that actually decided it — the geometry when the bar
/// could never have traded, the policy when the option was simply off.
fn entry_geometry(
    params: &StrategyParams,
    placement: &dyn Placement,
    bar: &Bar,
) -> Result<Opportunity, &'static str> {
    match placement.reach(params.side, bar) {
        Reach::Market => Ok(Opportunity::Market),
        // The body crossed the edge and finished beyond it — the one
        // geometry the retest option exists for. With the option off, the
        // policy is what held fire, and the badge says so rather than
        // blaming a bar that did its part.
        Reach::Cut { edge, retest_off } => match params.on_break {
            BreakPolicy::RetestLimit => Ok(Opportunity::Retest { edge }),
            BreakPolicy::Ignore => Err(retest_off),
        },
        // A body that never reached the placement could not have traded
        // whatever the policy says, so the geometry is the honest reason.
        Reach::Missed(reason) => Err(reason),
    }
}

/// What the last judged bar left standing on an instance.
///
/// Two shapes, because they are two different sentences. A [`Note::Held`] is
/// a gate refusing a signal — the badge frames it as "trigger held" and, once
/// the bar has passed, keeps it as *the last thing that was refused*. A
/// [`Note::Aside`] is a remark about the instance itself, true for as long as
/// it is armed and not worth remembering across bars.
///
/// The distinction earns its keep because a single quiet bar used to erase
/// the reason the last setup was declined, and the trader reads the badge
/// *after* the move, never during it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Note {
    Held(&'static str),
    Aside(&'static str),
}

impl Note {
    /// The line as the badge shows it on the bar it happened.
    fn line(self) -> String {
        match self {
            Self::Held(reason) => format!("trigger held: {reason}"),
            Self::Aside(remark) => remark.to_owned(),
        }
    }
}

/// A gate's refusal, and whether it is about the bar that just closed.
///
/// `fresh` is the difference between "this is why nothing happened just now"
/// and "this is the last thing that was refused". Both are worth showing;
/// only one of them is a statement about the present.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HoldReason {
    pub reason: &'static str,
    pub fresh: bool,
}

/// One strategy armed on one region.
pub struct ArmedStrategy {
    params: StrategyParams,
    trigger: Box<dyn Trigger>,
    /// The closed bars the trigger reads as history, bounded by its
    /// [`Trigger::history_bars`] and forgotten with its [`Trigger::reset`].
    closed: ClosedBars,
    state: ArmedState,
    /// What the bar just judged left standing, cleared by the next bar the
    /// trigger had nothing to say about.
    note: Option<Note>,
    /// The most recent gate that refused a signal, kept **across** the quiet
    /// bars that follow it.
    ///
    /// `note` alone was the whole story, and it was erased by the first bar
    /// carrying no signal — so the badge forgot why the setup the trader was
    /// watching had been declined, usually within seconds of them looking
    /// away. A refusal is cleared by something happening, not by nothing
    /// happening: an order going out, a re-arm, a re-warm.
    last_hold: Option<&'static str>,
    /// Whether the bar most recently fed to [`ArmedStrategy::on_closed_bar`]
    /// presented this instance's setup — judged with the account and the
    /// state machine deliberately left out. The alarm's closed-bar reading;
    /// the order path never consults it.
    last_close_opportunity: Option<Opportunity>,
    /// Whether the retest limit last rested carries a target to cancel at.
    resting_target: bool,
    /// Paused from the strategy desk: the trigger keeps warming and a live
    /// operation still completes, but no closed bar presents an opportunity
    /// and no signal becomes an order until it is resumed.
    paused: bool,
    /// The number the strategy desk names it by on its pane, given when it
    /// joins the pane's instances.
    desk_id: Option<u64>,
}

impl std::fmt::Debug for ArmedStrategy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ArmedStrategy")
            .field("params", &self.params)
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}

impl ArmedStrategy {
    /// A freshly armed instance.
    #[must_use]
    pub fn new(params: StrategyParams, trigger: Box<dyn Trigger>) -> Self {
        Self {
            params,
            trigger,
            closed: ClosedBars::default(),
            state: ArmedState::Armed,
            note: None,
            last_hold: None,
            last_close_opportunity: None,
            resting_target: false,
            paused: false,
            desk_id: None,
        }
    }

    /// The number the strategy desk names this instance by on its pane;
    /// `None` until [`crate::anchors::StrategyAnchors::arm`] gave it one.
    #[must_use]
    pub fn desk_id(&self) -> Option<u64> {
        self.desk_id
    }

    /// Give the instance its desk number. Kept for its life: a re-arm, a
    /// pause or a sibling's removal leaves it as it is.
    pub fn set_desk_id(&mut self, id: u64) {
        self.desk_id = Some(id);
    }

    /// Stop judging setups until [`Self::resume`]; nothing is owed, since a
    /// resting entry or a live position keeps its own course.
    pub fn pause(&mut self) {
        self.paused = true;
        self.last_close_opportunity = None;
    }

    /// Judge setups again from the next closed bar.
    pub fn resume(&mut self) {
        self.paused = false;
    }

    #[must_use]
    pub fn paused(&self) -> bool {
        self.paused
    }

    /// Why the **ruler** declined the last bar it judged, as a stable
    /// name, or `None` when the bar fired.
    ///
    /// [`Self::hold_reason`] answers the other half: it reports the *gates*
    /// — side, region, geometry, account — which only ever run on a bar
    /// the ruler already passed. A bar the ruler itself refused reaches no
    /// gate at all, so it leaves `hold_reason` untouched and the previous
    /// refusal standing; asking only that one is how a surface ends up
    /// reporting an older bar's gate as though it explained this bar. Read
    /// both, and prefer this one when it is `Some`: it is about the bar
    /// that just closed, always.
    ///
    /// Handed out as a value, not a sentence, for the same reason
    /// `hold_reason` is: an operator that is not looking at the chart has
    /// to be able to compare a name instead of parsing English. The prose
    /// with the numbers in it is the ruler's own
    /// [`status`](crate::Trigger::status), reachable through
    /// [`Self::trigger`].
    #[must_use]
    pub fn ruler_refusal(&self) -> Option<&'static str> {
        self.trigger.refusal()
    }

    #[must_use]
    pub fn params(&self) -> &StrategyParams {
        &self.params
    }

    /// What the next setup does: trade or only watch, sized `quantity`,
    /// protected by `bracket`. Side, ruler and state stay as they are, and a
    /// live operation keeps the order it was placed with.
    pub fn set_execution(
        &mut self,
        execution: Execution,
        quantity: Decimal,
        bracket: Option<PriceBracket>,
    ) {
        self.params.execution = execution;
        self.params.quantity = quantity;
        self.params.bracket = bracket;
    }

    /// Whether the last closed bar presented this instance's setup.
    ///
    /// This is the *opportunity*, not the trade: the account, the state
    /// machine and [`Execution::AlarmOnly`] have no say in it. A trader
    /// reading it is asking "did my setup just happen?", which stays true
    /// whether or not this instance was in a position to act — and that is
    /// precisely the question a [signal alarm](crate::SignalAlarm) sounds
    /// for someone who will act somewhere else.
    #[must_use]
    pub fn last_close_opportunity(&self) -> Option<Opportunity> {
        self.last_close_opportunity
    }

    /// The same question, asked of the bar still **forming**.
    ///
    /// Read-only by design, all the way down: the ruler is weighed rather
    /// than advanced ([`Trigger::preview`]), no state is touched, and no
    /// command can result. The answer is provisional — the bar keeps
    /// moving, and it may stop qualifying before it closes — so a consumer
    /// showing it owes the trader the word "preview".
    ///
    /// It reads the same two gate functions the order path does, so the
    /// alarm cannot come to answer this question differently from the
    /// strategy that will trade it.
    #[must_use]
    pub fn preview_opportunity(
        &self,
        bar: &Bar,
        placement: &dyn Placement,
        region_active: bool,
    ) -> Option<Opportunity> {
        if self.paused {
            return None;
        }
        let signal = self.trigger.preview(&self.closed.context(bar))?;
        signal_is_ours(&self.params, region_active, &signal).ok()?;
        entry_geometry(&self.params, placement, bar).ok()
    }

    #[must_use]
    pub fn state(&self) -> &ArmedState {
        &self.state
    }

    #[must_use]
    pub fn trigger(&self) -> &dyn Trigger {
        self.trigger.as_ref()
    }

    /// Feed already-closed bars to the trigger only — the arm-time (and
    /// post-reset re-arm) warmup. The state machine and its gates never
    /// see these bars: they closed before the instance existed, so a force
    /// bar among them must warm the ruler without stamping a "trigger
    /// held" note about a judgement that never happened.
    pub fn warm(&mut self, bars: &[Bar]) {
        for bar in bars {
            let _ = self.judge_closed(bar);
        }
        self.clear_notes();
    }

    /// The trigger's verdict on a closed bar, judged against the history
    /// before it; the bar then joins that history.
    fn judge_closed(&mut self, bar: &Bar) -> Option<Signal> {
        let signal = self.trigger.on_closed_bar(&self.closed.context(bar));
        self.closed.record(bar, self.trigger.history_bars());
        signal
    }

    /// Forget both the bar's note and the standing refusal — used where
    /// something actually happened: an order went out, or the instance was
    /// re-warmed onto a series it has not judged yet.
    fn clear_notes(&mut self) {
        self.note = None;
        self.last_hold = None;
    }

    /// Record a gate's refusal: the badge shows it on this bar, and keeps
    /// it as the last refusal after the bar has passed. One door, so a new
    /// gate cannot be added that names itself on the badge today and is
    /// forgotten by the next quiet bar.
    fn hold(&mut self, reason: &'static str) {
        self.note = Some(Note::Held(reason));
        self.last_hold = Some(reason);
    }
}

/// Project the protective bracket off the trigger bar's measurement. A
/// non-positive multiplier means "no leg on that side"; a promised leg that
/// prices at or below zero (or a zero projection) is a refusal, not a
/// silent drop.
fn project_bracket(
    side: Side,
    reference: Decimal,
    projection: Decimal,
    tp_mult: Decimal,
    sl_mult: Decimal,
) -> Option<Bracket> {
    let wants_tp = tp_mult > Decimal::ZERO;
    let wants_sl = sl_mult > Decimal::ZERO;
    if (wants_tp || wants_sl) && projection <= Decimal::ZERO {
        return None;
    }
    let towards = |mult: Decimal| match side {
        Side::Buy => reference + mult * projection,
        Side::Sell => reference - mult * projection,
    };
    let against = |mult: Decimal| match side {
        Side::Buy => reference - mult * projection,
        Side::Sell => reference + mult * projection,
    };
    let take_profit = wants_tp.then(|| towards(tp_mult));
    let stop_loss = wants_sl.then(|| against(sl_mult));
    if let Some(price) = take_profit
        && price <= Decimal::ZERO
    {
        return None;
    }
    if let Some(price) = stop_loss
        && price <= Decimal::ZERO
    {
        return None;
    }
    Some(Bracket::whole(stop_loss, take_profit))
}

#[cfg(test)]
#[path = "armed_tests.rs"]
mod armed_tests;
