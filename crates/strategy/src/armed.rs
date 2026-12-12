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
use quantick_trading::{Bracket, Command, OrderId, RejectReason, VenueEvent};
use rust_decimal::Decimal;

use crate::placement::{Placement, Reach};
use crate::signal_action::PriceBracket;
use crate::trigger::{ClosedBars, Signal, Trigger};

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

    /// Feed one closed bar. `region_active` is the caller's answer to "does
    /// the drawing still cover this bar in time?".
    ///
    /// `account_flat` must reflect the whole account, not just this
    /// instance's operation — a bot never trades against an open manual
    /// position, and it decides two things: whether a signal becomes an
    /// order, and whether a live operation has finished.
    ///
    /// It reads as a cross-region coupling, and one region's parked order
    /// muting another region's setup is a real complaint. It cannot be
    /// lifted here: `quantick-sim` models **one** netted position carrying
    /// **one** exit ladder, and a bracketed second entry on the same side
    /// replaces that ladder wholesale (the old legs are cancelled as
    /// `BracketReplaced`) — the first instance keeps a badge reading "in
    /// position" over a position whose protection it no longer owns. Giving each region its own account is
    /// a simulator change, and until it lands this flag is what keeps a
    /// stop attached to the operation that projected it.
    ///
    /// The trigger is fed **unconditionally** so its running averages stay
    /// warm across disarmed stretches; the gates only decide whether a
    /// signal becomes a command.
    pub fn on_closed_bar(
        &mut self,
        bar: &Bar,
        placement: &dyn Placement,
        region_active: bool,
        account_flat: bool,
    ) -> Vec<Command> {
        let signal = self.judge_closed(bar);
        // The *opportunity* is judged for every closed bar, whatever the
        // state machine is doing and whoever holds the account: it is a
        // statement about the setup, not about this instance's ability to
        // act on it. The alarm reads it from here, which is how a trader
        // executing on another platform still hears a signal their spent
        // one-shot instance would never trade.
        // A paused instance has no setups to report, so its alarm stays
        // silent while the ruler keeps warming.
        let judged = signal.as_ref().filter(|_| !self.paused);
        self.last_close_opportunity = judged.and_then(|signal| {
            signal_is_ours(&self.params, region_active, signal).ok()?;
            entry_geometry(&self.params, placement, bar).ok()
        });

        // A live operation ends the moment the account is flat again: its
        // bracket fired, or a human hand closed it — the instance does not
        // care which. Completing before judging the signal lets an Auto
        // instance treat this very bar as a fresh opportunity.
        if self.state == ArmedState::InPosition && account_flat {
            self.state = match self.params.rearm {
                Rearm::OneShot => ArmedState::Done,
                Rearm::Auto => ArmedState::Armed,
            };
        }

        if self.paused || self.state != ArmedState::Armed {
            return Vec::new();
        }
        // Every gate that holds a seen trigger names itself in the note, so
        // the badge never shows a bare "armed" over a force bar that did
        // nothing — the mystery that reads as a broken bot. A bar with no
        // signal clears the note and lets the trigger's own status narrate;
        // `last_hold` is what carries the refusal past it.
        let Some(signal) = signal else {
            self.note = None;
            return Vec::new();
        };
        if let Err(reason) = signal_is_ours(&self.params, region_active, &signal) {
            self.hold(reason);
            return Vec::new();
        }
        // The geometry runs before the account and before the projection: a
        // bar whose body never came near the region could not have traded
        // under any multiplier or any account state, and blaming an
        // unpriceable leg — or a busy account — there sends the trader
        // tuning something that was never the reason. The badge names the
        // gate that actually decided.
        let opportunity = match entry_geometry(&self.params, placement, bar) {
            Ok(opportunity) => opportunity,
            Err(reason) => {
                self.hold(reason);
                return Vec::new();
            }
        };
        // An instance that places no orders stops here, having judged the
        // bar exactly as a trading one would — geometry included, so its
        // badge still names what held a silent alarm. It is not disarmed
        // and not spent: it keeps watching, which is the whole reason a
        // trader arms one.
        if self.params.execution == Execution::AlarmOnly {
            // Something *was* judged and it qualified, so the standing
            // refusal is spent: a badge reading "last held: opposite side"
            // over a bar that just rang the alarm is the misinformation
            // `last_hold` exists to end.
            self.last_hold = None;
            self.note = Some(Note::Aside("alarm only — no order placed"));
            return Vec::new();
        }
        if !account_flat {
            self.hold("account not flat");
            return Vec::new();
        }
        // A size the consumer could not read — a ticket that says nothing —
        // holds rather than sending an order the simulator would refuse.
        if self.params.quantity <= Decimal::ZERO {
            self.hold("no order quantity");
            return Vec::new();
        }
        let edge = match opportunity {
            Opportunity::Market => {
                let Some(bracket) = self.project(&signal, signal.reference) else {
                    return Vec::new();
                };
                self.clear_notes();
                self.state = ArmedState::Fired {
                    order_id: None,
                    retest: false,
                };
                return vec![Command::PlaceMarket {
                    side: self.params.side,
                    quantity: self.params.quantity,
                    bracket,
                }];
            }
            Opportunity::Retest { edge } => edge,
        };
        let Some(bracket) = self.project(&signal, edge) else {
            return Vec::new();
        };
        // The projected legs anchor on the trigger bar, but the entry now
        // prices at the edge: a leg that does not clear the edge would be
        // dropped (or rejected) by the simulator, and "never fire
        // unprotected" makes that a reason to hold, not to fire bare.
        let legs_clear_edge = match self.params.side {
            Side::Sell => {
                bracket.stop_loss().is_none_or(|level| level > edge)
                    && bracket.take_profit().is_none_or(|level| level < edge)
            }
            Side::Buy => {
                bracket.stop_loss().is_none_or(|level| level < edge)
                    && bracket.take_profit().is_none_or(|level| level > edge)
            }
        };
        if !legs_clear_edge {
            self.hold("the retest bracket does not clear the edge");
            return Vec::new();
        }
        self.clear_notes();
        self.state = ArmedState::Fired {
            order_id: None,
            retest: true,
        };
        vec![Command::PlaceLimit {
            side: self.params.side,
            quantity: self.params.quantity,
            price: edge,
            bracket,
            // The projected target doubles as the order's expiry: the move
            // completing without the retest removes the reason to enter.
            cancel_at: bracket.take_profit(),
            // The flat gate held at fire time, but this order can rest for
            // hours: if a human opens a position while it waits, filling
            // would trade against that position — so the simulator stands
            // the order down at its own fill moment instead. "A bot never
            // trades against an open manual position" has to survive the
            // resting window, not just the trigger bar.
            flat_only: true,
        }]
    }

    /// The protective bracket for this signal, or `None` with the reason
    /// already on the badge. A promised leg that cannot be priced is a
    /// reason not to fire, never a reason to fire unprotected — and one
    /// definition of that refusal serves both the market entry and the
    /// retest limit. Fixed distances price off `entry`, where the order
    /// enters; the multiples off the signal's reference.
    fn project(&mut self, signal: &Signal, entry: Decimal) -> Option<Bracket> {
        let side = self.params.side;
        let bracket = match self.params.bracket {
            // A distance is a multiple of a unit projection.
            Some(legs) => project_bracket(side, entry, Decimal::ONE, legs.gain, legs.stop),
            None => project_bracket(
                side,
                signal.reference,
                signal.projection,
                self.params.tp_mult,
                self.params.sl_mult,
            ),
        };
        if bracket.is_none() {
            self.hold("the projection is not priceable");
        }
        bracket
    }

    /// Feed simulator events back in, and apply whatever the instance
    /// answers with. Call with the batch returned by applying this
    /// instance's own commands (placement acknowledgements and rejections
    /// are attributed by arrival there), and with every batch the simulator
    /// emits — prints *and* manual commands: a flatten from the human's
    /// hand sweeps the bot's pending entry through the same stream.
    ///
    /// The returned commands are the instance protecting itself: today only
    /// `ClosePosition` when the simulator dropped a promised protective leg
    /// at fill time (`BracketDropped` in the same batch as this instance's
    /// entry fill — netting and the flat gate make that attribution exact).
    /// The market outran the level between trigger close and fill, so the
    /// exit the leg would have taken is executed at the next print, late but
    /// honest, and the instance disarms as [`DisarmReason::ProtectionDropped`].
    /// Applying a returned `ClosePosition` emits no events of its own, so
    /// feeding its (empty) apply-result back is a no-op by construction.
    ///
    /// An instance bracketed by fixed distances ([`StrategyParams::bracket`])
    /// answers a clean entry fill with a `SetBracket` pricing both legs off
    /// the fill itself, before any later print, so the distances hold from
    /// the price actually paid. Refused, it leaves the legs the order
    /// carried. A fill that dropped a leg is closed as above instead: the
    /// re-price is withdrawn, so no answer can leave the position bare.
    #[must_use]
    pub fn on_sim_events(&mut self, events: &[VenueEvent]) -> Vec<Command> {
        // Whether this batch contains this instance's own entry fill: the
        // window in which a BracketDropped can only be about our bracket.
        let mut my_fill_in_batch = false;
        let mut commands = Vec::new();
        for event in events {
            match (&self.state, event) {
                (
                    ArmedState::Fired {
                        order_id: None,
                        retest,
                    },
                    VenueEvent::Placed(order),
                ) => {
                    self.state = ArmedState::Fired {
                        order_id: Some(order.id),
                        retest: *retest,
                    };
                }
                (ArmedState::Fired { order_id: None, .. }, VenueEvent::Rejected(reason)) => {
                    self.state = ArmedState::Disarmed {
                        reason: DisarmReason::EntryRejected(*reason),
                    };
                }
                (
                    ArmedState::Fired {
                        order_id: Some(id), ..
                    },
                    VenueEvent::Filled(fill),
                ) if fill.role == quantick_trading::FillRole::Entry(*id) => {
                    self.state = ArmedState::InPosition;
                    my_fill_in_batch = true;
                    let at_fill = (self.params.bracket).and_then(|legs| {
                        project_bracket(
                            self.params.side,
                            fill.price,
                            Decimal::ONE,
                            legs.gain,
                            legs.stop,
                        )
                    });
                    if let Some(bracket) = at_fill.filter(|bracket| !bracket.is_empty()) {
                        commands.push(Command::SetBracket {
                            stop_loss: bracket.stop_loss(),
                            take_profit: bracket.take_profit(),
                        });
                    }
                }
                (
                    ArmedState::Fired {
                        order_id: Some(id), ..
                    },
                    VenueEvent::Cancelled { order, reason },
                ) if order.id == *id => {
                    self.state = match reason {
                        // The order's own cancel-at level: the tape reached
                        // the projected target before the retest. No trade
                        // happened — an auto instance goes straight back to
                        // hunting, a one-shot stops with the reason named.
                        quantick_trading::CancelReason::PriceTouched => match self.params.rearm {
                            Rearm::Auto => ArmedState::Armed,
                            Rearm::OneShot => ArmedState::Disarmed {
                                reason: DisarmReason::TargetBeforeRetest,
                            },
                        },
                        // The order stood down because a human's position
                        // occupied the account at its fill moment. An auto
                        // instance returns to hunting (its fire gate will
                        // hold until the account is clean again); one shot
                        // stops with the reason on the badge.
                        quantick_trading::CancelReason::AccountOccupied => {
                            match self.params.rearm {
                                Rearm::Auto => ArmedState::Armed,
                                Rearm::OneShot => ArmedState::Disarmed {
                                    reason: DisarmReason::AccountOccupied,
                                },
                            }
                        }
                        // A human hand (or a reset) swept the entry away;
                        // the bot does not insist.
                        _ => ArmedState::Disarmed {
                            reason: DisarmReason::EntryCancelled,
                        },
                    };
                }
                (ArmedState::InPosition, VenueEvent::BracketDropped { .. }) if my_fill_in_batch => {
                    // "Never fire unprotected" extends past the fill: an
                    // operation whose promised leg could not be priced is
                    // closed, not ridden bare.
                    commands.retain(|command| !matches!(command, Command::SetBracket { .. }));
                    self.state = ArmedState::Disarmed {
                        reason: DisarmReason::ProtectionDropped,
                    };
                    commands.push(Command::ClosePosition);
                }
                _ => {}
            }
        }
        commands
    }

    /// Stop watching, with the reason the badge will show. An in-position
    /// instance hands its operation to the human: the position and its
    /// bracket live on in the simulator untouched.
    ///
    /// A *pending* entry is different — the bot asked for it and no human
    /// ever saw it fill, so the instance sweeps it on the way out: the
    /// returned commands cancel it, and the caller applies them to the
    /// simulator. (Under [`DisarmReason::TimelineReset`] the simulator's
    /// own reset is already cancelling everything with the honest reason,
    /// so nothing is returned — a second cancel would only address an id
    /// that no longer exists.) Before retest limits a pending entry lived
    /// for exactly one print; now it can rest for hours, which is what
    /// makes the sweep worth commanding.
    /// The cancel for this instance's still-pending entry, if one is
    /// resting or queued. One definition of "what the instance owes the
    /// simulator on the way out", shared by [`Self::disarm`] and every
    /// removal path in the consumer — two copies of this match would drift
    /// over the money path.
    #[must_use]
    pub fn pending_entry_cancel(&self) -> Option<Command> {
        match &self.state {
            ArmedState::Fired {
                order_id: Some(id), ..
            } => Some(Command::CancelOrder { id: *id }),
            _ => None,
        }
    }

    #[must_use = "apply the returned cleanup commands to the simulator"]
    pub fn disarm(&mut self, reason: DisarmReason) -> Vec<Command> {
        let cleanup = if matches!(reason, DisarmReason::TimelineReset) {
            Vec::new()
        } else {
            self.pending_entry_cancel().into_iter().collect()
        };
        self.state = ArmedState::Disarmed { reason };
        cleanup
    }

    /// Re-arm from `Done` or `Disarmed`. A live operation (`Fired`,
    /// `InPosition`) cannot be re-armed over; `Armed` is already armed.
    ///
    /// When the disarm reason says the *series itself* changed under the
    /// ruler ([`DisarmReason::resets_series`]) the trigger's running window
    /// is reset too: an average blending bodies from two different tapes
    /// would judge with a ruler no chart shows. The honest cost is a fresh
    /// warmup — which the consumer can pay down with [`Self::warm`] — and
    /// the badge narrates whatever remains.
    pub fn rearm(&mut self) {
        match &self.state {
            ArmedState::Disarmed { reason } if reason.resets_series() => {
                self.trigger.reset();
                self.closed.clear();
                self.clear_notes();
                self.state = ArmedState::Armed;
            }
            ArmedState::Done | ArmedState::Disarmed { .. } => {
                self.clear_notes();
                self.state = ArmedState::Armed;
            }
            ArmedState::Armed | ArmedState::Fired { .. } | ArmedState::InPosition => {}
        }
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

    /// The refusal standing over this instance: the reason, and whether it
    /// is about the bar that just closed.
    ///
    /// Both halves, because the reason alone is a claim about *now* and a
    /// standing refusal is not one. "account not flat" printed flat over an
    /// account the trader has since closed out of is the badge saying the
    /// bot is blocked when it is not — the same misinformation in the
    /// opposite direction from the silence this exists to end. A surface
    /// that shows a stale reason owes it a word (`last held`), and one with
    /// no room for that word shows only the fresh one.
    ///
    /// Handed out unframed so every surface phrases it for itself, and so
    /// an operator that is not looking at any of them can compare a value
    /// instead of parsing English out of `status_line`.
    #[must_use]
    pub fn hold_reason(&self) -> Option<HoldReason> {
        match self.note {
            Some(Note::Held(reason)) => Some(HoldReason {
                reason,
                fresh: true,
            }),
            Some(Note::Aside(_)) => None,
            None => self.last_hold.map(|reason| HoldReason {
                reason,
                fresh: false,
            }),
        }
    }

    /// One line for the on-chart badge.
    #[must_use]
    pub fn status_line(&self) -> String {
        if self.paused && self.state == ArmedState::Armed {
            return "paused".to_owned();
        }
        match &self.state {
            // Fresh first: the bar just judged is the most useful sentence
            // there is. Once it has passed, the ruler's live reading leads
            // and the last refusal rides behind it — the trader reads this
            // badge after the move, not during it.
            ArmedState::Armed => match (self.note, self.last_hold) {
                (Some(note), _) => format!("armed · {}", note.line()),
                (None, Some(held)) => {
                    format!("armed · {} · last held: {held}", self.trigger.status())
                }
                (None, None) => format!("armed · {}", self.trigger.status()),
            },
            ArmedState::Fired { retest: false, .. } => "fired · waiting for fill".to_owned(),
            // Only promise the self-cancel when the order actually carries
            // one: without a take-profit leg there is no target level.
            ArmedState::Fired { retest: true, .. } => {
                let wants_target = self
                    .params
                    .bracket
                    .map_or(self.params.tp_mult, |legs| legs.gain);
                if wants_target > Decimal::ZERO {
                    "retest limit resting at the edge · cancels at target".to_owned()
                } else {
                    "retest limit resting at the edge · until filled or disarmed".to_owned()
                }
            }
            ArmedState::InPosition => "in position".to_owned(),
            ArmedState::Done => "done · one shot".to_owned(),
            ArmedState::Disarmed { reason } => reason.label().to_owned(),
        }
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
