//! The paper-trading account: the money path, with no pixels in it.
//!
//! Everything here places, fills, protects, sizes and journals; nothing here
//! draws, reads a clock, opens a dialog or reads the environment.
//! The host hands it an [`AccountEnv`] and it answers with an [`AccountResponse`];
//! session files are named from venue time, never from a clock.

use crate::error::PaperError;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};

use quantick_engine::{Side, Trade};
use quantick_sim::{Simulator, history};
use quantick_trading::{
    Bracket, ClosedTrade, Command, OrderIntent, OrderRole, TradingVenue, VenueEvent,
};
use rust_decimal::Decimal;

use crate::format::{PositionSummary, fmt_decimal, position_word};
use crate::order_strategies::OrderStrategy;
use crate::plugin_api::Reason;
use crate::plugin_api::notices::{Message, YesNo};
use crate::report::replay_day::{self, DayResult};
use crate::report::sessions::{JournaledTrade, SessionKey};
use crate::risk_sizing::{Capital, HookRejected, InstrumentBook, RiskHook, RiskSettings};
use quantick_engine::civil::civil_utc;

mod auto_flatten;
mod broker_log;
mod capture_orders;
mod exit_plan;
mod journal;
mod lock;
mod lock_question;
mod notice;
mod order_locks;
mod orders;
mod other_account;
mod passed_stop;
mod readout;
mod reducing;
mod replay_lock;
mod risk;
mod ticket_edit;
mod unclear_close;
mod venues;

pub use auto_flatten::LockCloseNotice;
pub use capture_orders::{CaptureOrders, MAX_CAPTURE_RUNGS};
pub use exit_plan::ExitChoice;
pub use journal::{JournalExport, elide_path, export_csv, journal_export};
pub use lock::{EntryRefusal, REVERSE_WAITS, STRATEGY_ENTRY_LOCKED, STRATEGY_STOP_LOCKED};
pub use lock_question::{HeldPosition, LockQuestion, MAX_LOCK_QUESTIONS, QuestionKind, Unknown};
pub use notice::{AccountNotice, ToastKind};
pub use order_locks::{Became, OrderLocks, SCRIPT_LOCK};
pub use orders::STRATEGIES_SIM_ONLY;
pub use other_account::{EXIT_NOT_SENT, POSITION_TURNED};
pub use quantick_trading::broker::UNCLEAR_CLOSE;
pub use risk::RiskRefusal;
pub use ticket_edit::{MoneyEdit, RiskEdit, RiskEditText};
pub use venues::{BROKER_TRADES_FOLDER, PARKED_ENTRY_BLOCK, RECONNECTING_BLOCK};

/// How long before a replayed day a run's first close may be: the joined
/// previous day, over the longest holiday.
const RUN_REACH_MS: i64 = 14 * 24 * 60 * 60 * 1_000;

/// What the account is handed that only the ticket can know.
#[derive(Clone, Default)]
pub struct AccountEnv {
    /// The stop and target the ruler is holding out, if it is up.
    pub ruler_levels: Option<(Decimal, Decimal)>,
    /// The ticket's typed form, already read.
    pub form: TicketForm,
}

/// The three typed boxes, resolved to values.
///
/// `None` is "empty, or does not parse", which the account reads as "no
/// protection on this side" - exactly what the ticket meant.
#[derive(Clone)]
pub struct TicketForm {
    /// The quantity box: the number, or the complaint the ticket would make
    /// about what is in it.
    pub quantity: Result<Decimal, PaperError>,
    /// The two protective offsets, or `None` when **either** box holds text
    /// that is not a positive number.
    /// All-or-nothing: otherwise a ticket whose stop says `abc` would project a
    /// target-only bracket the trader never typed.
    pub offsets: Option<(Option<Decimal>, Option<Decimal>)>,
}

impl Default for TicketForm {
    fn default() -> Self {
        Self {
            quantity: Err(PaperError::invalid(
                "quantity must be a positive number - got ``",
            )),
            offsets: Some((None, None)),
        }
    }
}

impl TicketForm {
    /// The protective bracket the typed offsets describe around `reference`.
    /// A long's stop sits below and its target above; a short's the other way.
    pub fn bracket(&self, side: Side, reference: Decimal) -> Bracket {
        let Some((stop_offset, profit_offset)) = self.offsets else {
            return Bracket::none();
        };
        let (stop_loss, take_profit) = match side {
            Side::Buy => (
                stop_offset.map(|offset| reference.saturating_sub(offset)),
                profit_offset.map(|offset| reference.saturating_add(offset)),
            ),
            Side::Sell => (
                stop_offset.map(|offset| reference.saturating_add(offset)),
                profit_offset.map(|offset| reference.saturating_sub(offset)),
            ),
        };
        Bracket::whole(stop_loss, take_profit)
    }
}

/// What the account asked its host to do, and what it could not do itself.
#[derive(Default)]
pub struct AccountResponse {
    /// The acknowledgement waiting to be shown, if there is one.
    ///
    /// One slot on purpose: a queue would change which message a trader sees.
    pub toast: Option<AccountNotice>,
    /// What the lock scripts said, oldest first, for the strip on the chart; at
    /// most [`lock::MAX_LOCK_WORDS`].
    lock_words: Vec<Message>,
    /// What they asked beside it, oldest first, as many at most.
    lock_asks: Vec<(crate::route::Route, YesNo)>,
    /// A venue close attempted to change the journal since the host last asked.
    ///
    /// Raised for each Closed event journaled by [`PaperAccount::handle_events`]
    /// or [`PaperAccount::reset_timeline`]. This is an invalidation hint after
    /// an attempted write, not a persistence acknowledgement: failed writes
    /// may leave uncertain disk state, and still warrant a re-read.
    pub journal_changed: bool,
    /// The trading lock's close that did not go through, for a popup the
    /// trader dismisses. The newest replaces the one waiting.
    pub lock_close: Option<LockCloseNotice>,
    /// Exits not sent because another account is logged in, for the same popup.
    pub(crate) unsent_exits: Vec<String>,
    /// Cancels not sent while the lock's close was followed, for it too.
    pub(crate) unsent_cancels: Vec<String>,
    /// Closes that turned the position to the other side, for it too.
    pub(crate) turned: Vec<String>,
    /// The broker positions no lock watches now, when that changed.
    pub unwatched: Option<crate::route::UnwatchedNotice>,
}

/// The scripted demo's only state: how many prints it has seen.
struct PaperDemo {
    prints: u64,
}

/// What a timeline reset did, for the host to narrate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimelineReset {
    /// A position was open when the timeline was rebuilt under it.
    pub had_position: bool,
    /// Orders were resting or queued.
    pub had_orders: bool,
    /// Every close the reset forced reached the journal. `false` means a
    /// could-not-save warning is already waiting in the outbox, and a
    /// healthy acknowledgement must not paint over it.
    pub all_saved: bool,
}

/// Which side of a bracket a gesture is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Leg {
    StopLoss,
    TakeProfit,
}
impl Leg {
    /// The two-letter word on the line's tag and on its handle.
    pub fn word(self) -> &'static str {
        match self {
            Self::StopLoss => "SL",
            Self::TakeProfit => "TP",
        }
    }

    /// The working-order role this leg rests as once it arms.
    #[must_use]
    pub fn role(self) -> OrderRole {
        match self {
            Self::StopLoss => OrderRole::StopLoss,
            Self::TakeProfit => OrderRole::TakeProfit,
        }
    }

    /// The *other* leg's level within a bracket — the one the R:R read is
    /// measured against while this one is being dragged.
    pub fn other(self, bracket: Bracket) -> Option<Decimal> {
        match self {
            Self::StopLoss => bracket.take_profit(),
            Self::TakeProfit => bracket.stop_loss(),
        }
    }

    pub fn level(self, bracket: Bracket) -> Option<Decimal> {
        match self {
            Self::StopLoss => bracket.stop_loss(),
            Self::TakeProfit => bracket.take_profit(),
        }
    }

    /// The bracket with this leg set to `level` (`None` clears it) and the
    /// other leg untouched; every amendment goes through here, so none drops the
    /// leg nobody was touching.
    pub fn applied(self, bracket: Bracket, level: Option<Decimal>) -> Bracket {
        match self {
            Self::StopLoss => Bracket::whole(level, bracket.take_profit()),
            Self::TakeProfit => Bracket::whole(bracket.stop_loss(), level),
        }
    }

    /// Whether this leg's price sits **above** the entry, for `side`.
    ///
    /// Geometry, not meaning: a short's stop is above its entry *and* on the losing
    /// side, so do not fold `decide_pending_leg`'s profit-side test into this.
    pub fn sits_above_entry(self, side: Side) -> bool {
        matches!(
            (self, side),
            (Self::TakeProfit, Side::Buy) | (Self::StopLoss, Side::Sell)
        )
    }
}
/// The paper-trading account: the money path, and nothing the ticket draws.
pub struct PaperAccount {
    /// Where orders actually go: the simulator always, plus a broker venue when a
    /// broker route is armed; the route decides which (see [`crate::route`]).
    venue: venues::Venues,
    /// Where broker round trips are journaled, apart from the paper ones.
    broker_journal: venues::BrokerJournal,
    /// Symbol the journal writes under; follows the app's active symbol.
    symbol: String,
    dir: PathBuf,
    /// Current session file, named after the first closed trade.
    journal_path: Option<PathBuf>,
    /// The file the trade counter below counts, and the counter: seeded
    /// from that file when the account opens it, one more per row written.
    journal_refs: Option<(PathBuf, history::TradeRefs)>,
    /// Every file this host has journaled to. The ledger excludes them
    /// all — their trades are still in the simulator, which keeps closed
    /// trades across every retarget.
    session_journal_paths: Vec<PathBuf>,
    /// The session source each of the simulator's closed trades closed
    /// under, index-aligned with `sim.closed_trades()` — the export must
    /// not stamp a pre-switch trade with the current source.
    session_trade_sources: Vec<history::SessionSource>,
    /// The session file and file trade each of those trades was journaled
    /// as, index-aligned the same way; `None` for a close no file under the
    /// trades folder holds. The ledger groups and tags this session's rows by it.
    session_trade_at: Vec<Option<JournaledTrade>>,
    /// A failed journal write warns once, not once per trade.
    journal_warned: bool,
    /// Where this session's trades come from — the tab's feed sets it,
    /// the journal header records it.
    session_source: history::SessionSource,
    strategies: Vec<OrderStrategy>,
    /// Which strategy the ticket is set to; `None` is the bare order the
    /// trader brackets by hand.
    exit: ExitChoice,
    /// The saved plans' own file could not be read this session.
    plans_unread: bool,
    /// The finest precision this instrument's prints have actually shown,
    /// as a number of decimal places.
    /// Taken from the tape, not one print: `78112.57000000` has raw scale eight and
    /// real step two, and the next print may normalize to zero.
    tick_scale: u32,
    /// The instrument's price tick, when the host knows it (a feed's
    /// `symbol_widgets` tick): the grid a broker route's prices land on.
    /// `None` until told, and forgotten on a symbol switch.
    price_tick: Option<Decimal>,
    /// How this market's prices are written, as the host says each frame.
    prices: crate::format::Prices,
    /// What one trade may lose, and whether an entry over it is refused.
    risk: RiskSettings,
    /// The practice capital, one amount per currency. Never summed across
    /// currencies and never converted between them.
    capital: Capital,
    /// What one point of each instrument is worth, by bare symbol. Declared
    /// by the trader; nothing here derives it from the tape.
    instrument_money: InstrumentBook,
    /// The instrument catalog and how P&L reads; see [`crate::pnl`].
    pnl: crate::pnl::PnlSettings,
    /// The tab's feed id, for a trader's catalog entry that names feeds.
    feed: String,
    /// Money a launch hook asked for, waiting for the tab to learn which
    /// symbol it opens on. Spent once, on the first symbol.
    hook_money: Option<quantick_trading::InstrumentMoney>,
    /// Whether a launch hook set the risk per trade for this run.
    risk_from_hook: bool,
    /// The scripted demo (`QUANTICK_PAPER_DEMO=1` in `app`), for screenshot
    /// and validation runs; `None` in normal use.
    demo: Option<PaperDemo>,
    /// Whether anything is listening for per-print simulator events (armed
    /// strategy instances). Off, `on_trade` buffers nothing.
    bot_listening: bool,
    /// Per-print events buffered for the strategy instances since the last
    /// drain; only ever non-empty while `bot_listening`.
    bot_events: Vec<VenueEvent>,
    /// What this module asked its host to do. Drained by the ticket
    /// after every call; see [`AccountResponse`].
    outbox: AccountResponse,
    /// Contracts the next print closes: the price had passed their stop at the fill.
    passed_stop: Decimal,
    /// The ladder part that covers some of them too, and how many.
    passed_on: Option<(quantick_trading::OcoId, Decimal)>,
    /// This account's seat at the host's trading lock, judging entries,
    /// counting closes and holding its open result; `None` until a host
    /// hands one (`lock.rs`).
    lock: Option<crate::trading_lock::LockSeat>,
    /// The lock of the recording this chart plays (`replay_lock.rs`).
    replay_lock: replay_lock::ReplayLock,
    /// The first press of a flatten over a close with no answer.
    asked: unclear_close::Asked,
    /// How the trader wants the lock's price-axis marks drawn; shared by
    /// every tab and remembered in the sidecar.
    lock_mark: crate::trading_lock::MarkDisplay,
    /// What a script lock would be asked; off until asked for.
    lock_questions: lock_question::LockQuestions,
    /// The locks the host keeps beside the trading lock.
    order_locks: order_locks::OrderLockDoor,
}
impl PaperAccount {
    /// Take an entry at the market, protected by `ticket`.
    ///
    /// `false` when the entry was refused before it reached the venue.
    pub fn market(
        &mut self,
        side: Side,
        reference: Decimal,
        ticket: Bracket,
        env: &AccountEnv,
    ) -> bool {
        self.market_events(side, reference, ticket, env).is_ok()
    }

    /// [`Self::market`], answering with what the venue did.
    ///
    /// # Errors
    ///
    /// The entry was refused before it reached the venue, the reason posted: a
    /// lock's comes with it, any other is `None`.
    pub fn market_events(
        &mut self,
        side: Side,
        reference: Decimal,
        ticket: Bracket,
        env: &AccountEnv,
    ) -> Result<Vec<VenueEvent>, Option<Reason>> {
        // The same sources the aim reads, in the same order, so an armed ladder and the
        // risk per trade govern a toolbar press as much as the aim.
        let Some((quantity, bracket)) = self.entry_size(side, reference, ticket, env, false) else {
            return Err(None);
        };
        let admit = match self.lock_entry(side, quantity, reference, &bracket, false) {
            Ok(admit) => admit,
            Err(refusal) => {
                self.say_lock_refusal(&refusal);
                return Err(Some(refusal));
            }
        };
        let intent = OrderIntent::market(side, admit.quantity)
            .with_bracket(admit.protection(side, &bracket));
        let events = self.venue.submit(intent);
        self.handle_events(events.clone());
        self.say_lock_note(&admit, &events);
        Ok(events)
    }

    /// Feed one live print through the simulator and act on what it did.
    pub fn on_trade(&mut self, trade: &Trade) {
        self.observe_precision(trade);
        self.replay_played(trade.timestamp_ms);
        let route = self.route_kind();
        self.hold_to_reducing();
        self.leave_to_ladder(trade.price);
        let before = self.before_print();
        self.send_passed_close(trade.price);
        let events = self.venue.on_trade(trade);
        let passed = before.and_then(|before| before.after(&events));
        self.handle_events_from(events, route);
        self.close_passed_stop(passed);
        self.watch_lock();
        self.watch_reductions();
        if self.demo.is_some() {
            self.run_demo_step();
        }
    }

    /// Point the account at an instrument. `None` when nothing changed,
    /// `Some(arriving)` when it did.
    ///
    /// `arriving` is the caller's to act on: leaving an instrument forgets its
    /// geometry, and arriving at the first one is not a departure.
    pub fn set_symbol(&mut self, symbol: &str) -> Option<bool> {
        if self.symbol == symbol {
            return None;
        }
        let arriving = self.symbol.is_empty();
        self.symbol = symbol.to_owned();
        self.outbox.lock_words.clear();
        self.outbox.lock_asks.clear();
        // Hook money lands on the symbol the tab opens with: nothing names it until
        // now. Spent once; a later switch is a real switch.
        if let Some(money) = self.hook_money.take() {
            self.instrument_money.insert(symbol.to_owned(), money);
        }
        // The tick is the *instrument's*, and it only ever ratchets finer:
        // carried across a switch it would price the next market's ruler and
        // ladders in a precision that market has never printed.
        self.tick_scale = 0;
        self.price_tick = None;
        self.prices = crate::format::Prices::default();
        self.journal_path = None;
        if let Some(broker) = self.venue_broker_mut() {
            // Never closes anything: the broker's orders stay where they are.
            let events = broker.set_symbol(symbol);
            self.handle_events(events);
        }
        Some(arriving)
    }

    /// An account journaling to `dir`, on the deterministic paper simulator,
    /// with no risk per trade standing and no scripted demo.
    /// The host resolves the folder; this crate reads no config or environment.
    #[must_use]
    pub fn with_trades_dir(dir: PathBuf) -> Self {
        Self::with_venue(dir, Box::new(Simulator::new()))
    }

    /// An account journaling to `dir` and trading on `venue` (a configured simulator,
    /// a test double or a broker adapter); otherwise as [`Self::with_trades_dir`].
    #[must_use]
    pub fn with_venue(dir: PathBuf, venue: Box<dyn TradingVenue>) -> Self {
        Self {
            venue: venues::Venues::new(venue),
            broker_journal: venues::BrokerJournal::default(),
            symbol: String::new(),
            dir,
            journal_path: None,
            journal_refs: None,
            session_journal_paths: Vec::new(),
            session_trade_sources: Vec::new(),
            session_trade_at: Vec::new(),
            journal_warned: false,
            session_source: history::SessionSource::Live,
            strategies: Vec::new(),
            exit: ExitChoice::Manual,
            plans_unread: false,
            tick_scale: 0,
            price_tick: None,
            prices: crate::format::Prices::default(),
            risk: RiskSettings::default(),
            capital: Capital::new(),
            instrument_money: InstrumentBook::new(),
            pnl: crate::pnl::PnlSettings::default(),
            feed: String::new(),
            risk_from_hook: false,
            hook_money: None,
            demo: None,
            bot_listening: false,
            bot_events: Vec::new(),
            outbox: AccountResponse::default(),
            passed_stop: Decimal::ZERO,
            passed_on: None,
            lock: None,
            replay_lock: replay_lock::ReplayLock::default(),
            asked: unclear_close::Asked::default(),
            lock_mark: crate::trading_lock::MarkDisplay::default(),
            lock_questions: lock_question::LockQuestions::default(),
            order_locks: order_locks::OrderLockDoor::default(),
        }
    }

    /// This account, with the risk per trade a launch hook asked for.
    ///
    /// An explicit request for one run, so it outranks whatever the host
    /// restores from its sidecar afterwards — [`Self::risk_from_hook`] is
    /// how the host knows not to. The hook's instrument money, if it named
    /// any, waits for the first symbol the host names.
    #[must_use]
    pub fn with_risk_hook(mut self, hook: RiskHook) -> Self {
        self.risk = hook.settings;
        self.capital = hook.capital;
        self.hook_money = hook.money;
        self.risk_from_hook = true;
        self
    }

    /// This account, running the scripted demo: a fixed sequence of ordinary
    /// simulator commands driven by print count (see [`Self::run_demo_step`]).
    #[must_use]
    pub fn with_demo(mut self) -> Self {
        self.demo = Some(PaperDemo { prints: 0 });
        self
    }

    /// This account with a run's launch hooks told to it: the risk spec,
    /// parsed by [`crate::risk_sizing::parse_hook`], and the scripted demo.
    /// A spec that does not parse leaves the risk off and comes back as the
    /// refusal for the host to report.
    #[must_use]
    pub fn with_launch_hooks(self, risk: Option<&str>, demo: bool) -> (Self, Option<HookRejected>) {
        let mut account = self;
        let mut rejected = None;
        if let Some(spec) = risk {
            match crate::risk_sizing::parse_hook(spec) {
                Some(hook) => account = account.with_risk_hook(hook),
                None => {
                    rejected = Some(HookRejected {
                        value: spec.to_owned(),
                    });
                }
            }
        }
        if demo {
            account = account.with_demo();
        }
        (account, rejected)
    }

    /// Post an acknowledgement to the one outbox slot ([`AccountResponse::toast`]);
    /// this module owns no lane and no clock. A [`ToastKind::Note`]: a
    /// broker's notice or refusal goes through [`Self::say`] with its own kind.
    pub fn set_toast(&mut self, message: String) {
        self.say(ToastKind::Note, message);
    }

    fn say(&mut self, kind: ToastKind, words: String) {
        self.outbox.toast = Some(self.with_warning(AccountNotice { kind, words }));
    }

    /// The acknowledgement waiting, if any, left where it is.
    #[must_use]
    pub fn peek_toast(&self) -> Option<&String> {
        self.outbox.toast.as_ref().map(|notice| &notice.words)
    }

    /// The acknowledgement waiting, once, with its kind.
    pub fn take_notice(&mut self) -> Option<AccountNotice> {
        self.outbox.toast.take()
    }

    /// The words of [`Self::take_notice`] alone, for a test.
    #[cfg(any(test, feature = "test-support"))]
    pub fn take_toast(&mut self) -> Option<String> {
        self.take_notice().map(|notice| notice.words)
    }

    pub(crate) fn say_unwatched(&mut self, notice: crate::route::UnwatchedNotice) {
        self.outbox.unwatched = Some(notice);
    }

    /// The broker positions no lock watches now, once per change.
    pub fn take_unwatched(&mut self) -> Option<crate::route::UnwatchedNotice> {
        self.outbox.unwatched.take()
    }

    /// Whether a close was journaled since the last ask, clearing the flag.
    /// See [`AccountResponse::journal_changed`].
    pub fn take_journal_changed(&mut self) -> bool {
        std::mem::take(&mut self.outbox.journal_changed)
    }

    /// Point the journal at `dir` without acknowledging it or restarting the
    /// session file.
    ///
    /// Test support; a trader's own pick goes through [`Self::set_trades_dir`].
    pub fn redirect_history_dir(&mut self, dir: PathBuf) {
        self.dir = dir;
    }

    #[must_use]
    pub fn trades_dir(&self) -> &Path {
        &self.dir
    }

    /// The session file the next close appends to, once a close has named
    /// one; `None` before the first close and after every retarget.
    #[must_use]
    pub fn journal_path(&self) -> Option<&Path> {
        self.journal_path.as_deref()
    }

    /// How the replayed day spanning `day` went for this chart's run. Reads
    /// session files, so a caller keeps the answer.
    #[must_use]
    pub fn day_result(&self, day: RangeInclusive<i64>) -> DayResult {
        let run = (self.journal_path()).and_then(|path| SessionKey::of(self.trades_dir(), path));
        let named = utc_compact(day.start() - RUN_REACH_MS)..=utc_compact(*day.end());
        let saved = replay_day::saved_rows(self.trades_dir(), self.symbol(), named);
        DayResult::count(
            run,
            self.simulator_trades(),
            self.session_trade_at(),
            &saved,
            day,
        )
    }

    /// Every file this session has journaled to — what a reader of the
    /// saved history excludes, because those trades are still in the venue.
    #[must_use]
    pub fn session_journal_paths(&self) -> &[PathBuf] {
        &self.session_journal_paths
    }

    /// Where each of this session's simulator closes was journaled,
    /// index-aligned with [`Self::simulator_trades`]; `None` where no file
    /// under the trades folder holds the close.
    #[must_use]
    pub fn session_trade_at(&self) -> &[Option<JournaledTrade>] {
        &self.session_trade_at
    }

    /// The source each of this session's simulator closes closed under,
    /// index-aligned with [`Self::simulator_trades`].
    #[must_use]
    pub fn session_trade_sources(&self) -> &[history::SessionSource] {
        &self.session_trade_sources
    }

    /// Point the journal somewhere new, in-session — the panel's folder
    /// picker. Files already written stay exactly where they are; the next
    /// close opens a new session file under the new folder. Returns whether it
    /// changed: the host's cue to re-read history.
    pub fn set_trades_dir(&mut self, dir: PathBuf) -> bool {
        if self.dir == dir {
            return false;
        }
        self.dir = dir;
        self.journal_path = None;
        self.journal_warned = false;
        // Their files stay in the old folder, which no session key of the
        // new one names.
        self.session_trade_at.fill(None);
        self.set_toast(format!("SIM: trades now save to {}", elide_path(&self.dir)));
        true
    }

    /// Follow the tab's feed: a session is wholly live or wholly a
    /// replay, and the journal's header records which; a change retargets the journal.
    /// Told at every attach: a recording gets a lock day of its own each time.
    pub fn set_session_source(&mut self, source: history::SessionSource) {
        let changed = self.session_source != source;
        if changed {
            self.session_source = source;
            self.journal_path = None;
        }
        // Another recording is another day, also of the same market.
        if changed || source == history::SessionSource::Replay {
            self.outbox.lock_words.clear();
            self.outbox.lock_asks.clear();
        }
        self.renew_replay_lock();
    }

    #[must_use]
    pub fn session_source(&self) -> history::SessionSource {
        self.session_source
    }

    /// Seed the mark from backfilled history — never fills (look-ahead).
    pub fn seed(&mut self, trade: &Trade) {
        self.observe_precision(trade);
        self.replay_landed(trade.timestamp_ms);
        self.venue.seed(trade);
    }

    /// Fold one print's own precision into the instrument's, so the tick the
    /// ruler and the strategies step in is the smallest move the tape has
    /// shown rather than whatever the last print happened to look like.
    pub fn observe_precision(&mut self, trade: &Trade) {
        self.tick_scale = self.tick_scale.max(trade.price.normalize().scale());
    }

    /// Turn per-print event buffering for the strategy instances on or off.
    pub fn set_bot_listening(&mut self, listening: bool) {
        self.bot_listening = listening;
        if !listening {
            self.bot_events.clear();
        }
    }

    /// Everything the simulator reported on prints since the last drain,
    /// for the strategy instances to attribute by order id.
    #[must_use]
    pub fn drain_bot_events(&mut self) -> Vec<VenueEvent> {
        std::mem::take(&mut self.bot_events)
    }

    /// Whether the account is *clean* — the gate an armed strategy checks
    /// before firing. Not just "no position": a queued market entry or a
    /// resting order is a position about to exist, and two instances
    /// co-triggered by one bar must not both pass this gate and stack.
    /// A bot fires only into an account with no position, no resting
    /// orders and nothing queued — the human's included.
    #[must_use]
    pub fn is_flat(&self) -> bool {
        self.venue.is_idle()
    }

    /// Whether what is open here forbids another recording on the chart. A
    /// finished replay can never close a simulated position, and the next
    /// recording opened flattens it.
    #[must_use]
    pub fn holds_recording(&self, finished: bool) -> bool {
        let simulated = finished && !self.broker_shown();
        !self.is_flat() && !simulated || self.leave_block().is_some()
    }

    /// The last price the venue was shown, or `None` before the first print.
    #[must_use]
    pub fn mark_price(&self) -> Option<Decimal> {
        self.venue.mark_price()
    }

    /// One step of the scripted demo: a fixed command sequence by print
    /// count — an entry, brackets, a partial, a flatten, a resting order,
    /// a short round trip — so every surface has something honest to show.
    pub fn run_demo_step(&mut self) {
        // The scripted demo is a simulator script: never on a broker.
        if self.broker_shown() {
            return;
        }
        let Some(demo) = &mut self.demo else { return };
        demo.prints += 1;
        let prints = demo.prints;
        let Some(mark) = self.venue.mark_price() else {
            return;
        };
        // Scale-free distance: 0.2% of the mark, snapped to its precision.
        let offset = (mark * Decimal::new(2, 3)).round_dp(mark.scale());
        let has_position = self.venue.position().is_some();
        let command = match prints {
            5 => Command::PlaceMarket {
                side: Side::Buy,
                quantity: Decimal::ONE,
                bracket: Bracket::none(),
            },
            12 => Command::SetBracket {
                stop_loss: Some(mark.saturating_sub(offset)),
                take_profit: Some(mark.saturating_add(offset.saturating_add(offset))),
            },
            80 if has_position => Command::ClosePartial {
                quantity: Decimal::new(5, 1),
            },
            160 => Command::Flatten,
            220 => Command::PlaceLimit {
                side: Side::Buy,
                quantity: Decimal::ONE,
                price: mark.saturating_sub(offset.saturating_add(offset)),
                bracket: Bracket::none(),
                cancel_at: None,
                flat_only: false,
            },
            260 => Command::PlaceMarket {
                side: Side::Sell,
                quantity: Decimal::ONE,
                bracket: Bracket::none(),
            },
            340 if has_position => Command::ClosePosition,
            _ => return,
        };
        let events = self.dispatch(command);
        self.handle_events(events);
    }

    /// Whether the simulator has a price to trade against — the toolbar
    /// buttons disable themselves (with the reason) until this is true.
    #[must_use]
    pub fn ready(&self) -> bool {
        self.venue.mark_price().is_some()
    }

    /// The open position as the chrome reports it: side, size, entry, the
    /// open profit at the current mark and what guards it
    /// ([`Self::position_bracket`]). `None` while flat.
    #[must_use]
    pub fn position_summary(&self) -> Option<PositionSummary> {
        let position = self.venue.position()?;
        let guard = self.position_bracket(position);
        Some(PositionSummary {
            side: position.side,
            quantity: position.quantity,
            avg_price: position.avg_price,
            open_points: self
                .venue
                .mark_price()
                .map(|mark| position.open_points(mark)),
            // A whole level the position holds besides its rungs still fires.
            stop_loss: position.stop_loss.or(guard.stop_loss()),
            take_profit: position.take_profit.or(guard.take_profit()),
            laddered: guard.is_laddered(),
            last_read: self.last_read(),
        })
    }

    /// Close the position and cancel every pending order: the trading lock's
    /// way, and "Flatten first". A press is [`Self::flatten_by_hand`].
    pub fn flatten(&mut self) -> Vec<VenueEvent> {
        let events = self.venue.act(|venue| venue.flatten());
        self.handle_events(events.clone());
        events
    }

    /// `Close 1 LONG` while a position is open — the toolbar's exit button
    /// label. `None` while flat, which is what removes the button.
    #[must_use]
    pub fn close_button_label(&self) -> Option<String> {
        let position = self.venue.position()?;
        Some(format!(
            "Close {} {}",
            fmt_decimal(position.quantity),
            position_word(position.side),
        ))
    }

    /// This session's closed round trips on the venue orders go to, oldest
    /// first: the simulator's, or the broker's while it is routed. The chart's
    /// marks read each source on its own (`simulator_trades`, the broker
    /// journal), not this.
    #[must_use]
    pub fn session_trades(&self) -> &[ClosedTrade] {
        self.venue.closed_trades()
    }

    /// The resting entry orders, in placement order — the simulator's own
    /// view, read-only.
    #[must_use]
    pub fn working_orders(&self) -> &[quantick_trading::Order] {
        self.venue.working_orders()
    }

    /// The instrument this account is aimed at. Empty before the host names
    /// the opening symbol.
    #[must_use]
    pub fn symbol(&self) -> &str {
        &self.symbol
    }

    /// The venue orders go to, read-only.
    #[must_use]
    pub fn venue(&self) -> &dyn TradingVenue {
        self.venue.active()
    }

    /// The venue itself, for a test that rests its own orders. What it
    /// answers must still come back through [`Self::handle_events`], or the
    /// journal, the acknowledgements and the bot buffer never hear of it.
    #[cfg(any(test, feature = "test-support"))]
    pub fn venue_mut(&mut self) -> &mut dyn TradingVenue {
        self.venue.shown_mut()
    }

    /// The source rebuilt its timeline (replay seek, feed or symbol switch,
    /// restart): pending orders are swept and the position flattens at the
    /// last mark, labeled `reset` — never silently. Every forced close is
    /// journaled, the session file ends with the tape session, and the bot
    /// buffer is emptied so events from the torn-down timeline cannot leak
    /// into an instance's next life.
    pub fn reset_timeline(&mut self) -> TimelineReset {
        let had_position = self.venue.position().is_some();
        let had_orders = !self.venue.working_orders().is_empty() || self.venue.in_flight() > 0;
        let events = self.venue.reset();
        let mut all_saved = true;
        for event in events {
            if let VenueEvent::Closed {
                trade,
                broker_account,
            } = event
            {
                all_saved &= self.save_close(&trade, broker_account);
                // The same invalidation law as handle_events, including a
                // failed write. Do not erase an earlier hint on a quiet reset.
                self.outbox.journal_changed = true;
            }
        }
        // A reset ends the tape session, so it ends the file session too:
        // the next close opens a fresh file (same venue stamp lands as `.rerun-N`).
        self.journal_path = None;
        self.bot_events.clear();
        self.replay_jumped();
        TimelineReset {
            had_position,
            had_orders,
            all_saved,
        }
    }

    fn save_close(
        &mut self,
        trade: &ClosedTrade,
        broker_account: Option<quantick_trading::TradeMode>,
    ) -> bool {
        self.count_close(trade, broker_account);
        match broker_account {
            Some(mode) => self.journal_broker(trade, mode),
            None => self.journal(trade),
        }
    }

    /// One funnel for everything the simulator reports: closures are
    /// journaled, fills and closures toast, rejections teach — and while a
    /// bot is listening, every batch is buffered for the armed instances too.
    /// Buffering *here* is what lets a manual flatten's `Cancelled` reach the
    /// instance whose pending entry it swept: manual commands and prints flow
    /// through this one funnel alike. `apply_strategy_command` also lands here, so its instance sees its own
    /// acknowledgement twice; every transition consumes its trigger, so that is safe.
    pub fn handle_events(&mut self, events: Vec<VenueEvent>) {
        self.handle_events_from(events, self.route_kind());
    }

    fn handle_events_from(&mut self, events: Vec<VenueEvent>, route: crate::route::Route) {
        if self.bot_listening && !events.is_empty() {
            self.bot_events.extend(events.iter().cloned());
        }
        // Every acknowledgement leads with where the order went: a broker's
        // refusal is its own text, verbatim, after the route's word.
        let word = route.word();
        let broker = route.is_broker();
        for event in events {
            if broker {
                broker_log::log_broker_event(&event, word, &self.symbol);
            }
            self.note_broker(&event);
            self.note_lock_close(&event, route);
            self.note_reduction(&event);
            match event {
                VenueEvent::Rejected(reason) => {
                    let leaves = self.refusal_leaves(&reason);
                    let kind = ToastKind::of_refusal(&reason);
                    self.say(kind, format!("{word}: {reason}{leaves}"));
                }
                VenueEvent::BracketDropped { reason } => {
                    let kind = ToastKind::of_refusal(&reason);
                    self.say(kind, format!("{word}: dropped at the fill - {reason}"));
                }
                VenueEvent::Notice(notice) => {
                    if !matches!(notice, quantick_trading::VenueNotice::Acknowledged { .. }) {
                        self.say(ToastKind::of_notice(&notice), format!("{word}: {notice}"));
                    }
                }
                VenueEvent::Filled(fill) => {
                    if matches!(fill.role, quantick_trading::FillRole::Entry(_)) {
                        self.set_toast(format!(
                            "{word} fill: {} {} @ {}",
                            side_word(fill.side),
                            fmt_decimal(fill.quantity),
                            self.prices.average(fill.price),
                        ));
                    }
                }
                VenueEvent::Closed {
                    trade,
                    broker_account,
                } => {
                    let saved = self.save_close(&trade, broker_account);
                    let word = broker_account.map_or("SIM", |mode| {
                        history::SessionSource::Broker(mode).account_label()
                    });
                    // The report reads from disk; a flag tells the host to re-read, and leaves
                    // skipping that work while no window is open to the host.
                    self.outbox.journal_changed = true;
                    // The toast slot holds one message: a healthy "closed"
                    // must not paint over the could-not-save warning.
                    if saved {
                        self.set_toast(format!(
                            "{word} closed: {} {} for {} ({})",
                            position_word(trade.side),
                            fmt_decimal(trade.quantity),
                            self.trade_pnl_text(&trade),
                            self.exit_words(&trade),
                        ));
                    }
                }
                // The two cancels the *tape* performs: a chip vanishing with no narration
                // reads as a glitch, so these toast too.
                VenueEvent::Cancelled {
                    order,
                    reason: quantick_trading::CancelReason::PriceTouched,
                } => {
                    self.set_toast(format!(
                        "{word} cancelled {}: target traded first",
                        order.id
                    ));
                }
                VenueEvent::Cancelled {
                    order,
                    reason: quantick_trading::CancelReason::AccountOccupied,
                } => {
                    self.set_toast(format!(
                        "{word} stood down {}: account busy at its price",
                        order.id
                    ));
                }
                // A ladder's own bookkeeping toasts too: up to eight chips can vanish at once.
                VenueEvent::Cancelled {
                    order,
                    reason: quantick_trading::CancelReason::OcoFilled,
                } => {
                    self.set_toast(format!("{word} cancelled {}: its pair filled", order.id));
                }
                VenueEvent::Cancelled {
                    order,
                    reason: quantick_trading::CancelReason::PositionClosed,
                } => {
                    self.set_toast(format!(
                        "{word} cancelled {}: the position it protected is closed",
                        order.id
                    ));
                }
                VenueEvent::Cancelled {
                    order,
                    reason: quantick_trading::CancelReason::BracketReplaced,
                } => {
                    self.set_toast(format!(
                        "{word} cancelled {}: protection replaced",
                        order.id
                    ));
                }
                // The broker expired or cancelled it at the terminal.
                VenueEvent::Cancelled {
                    order,
                    reason: quantick_trading::CancelReason::Venue,
                } => {
                    self.set_toast(format!("{word} cancelled {} at the broker", order.id));
                }
                _ => {}
            }
        }
    }
}

pub fn side_word(side: Side) -> &'static str {
    match side {
        Side::Buy => "buy",
        Side::Sell => "sell",
    }
}

/// `YYYYMMDD-HHMMSS` in UTC from epoch milliseconds — session file names
/// derive from venue time, so the same replay run names the same file.
pub fn utc_compact(timestamp_ms: i64) -> String {
    let (year, month, day, hour, minute, second) = civil_utc(timestamp_ms);
    format!("{year:04}{month:02}{day:02}-{hour:02}{minute:02}{second:02}")
}

#[cfg(test)]
mod home_tests;
#[cfg(test)]
mod lock_tests;
#[cfg(test)]
mod passed_stop_tests;
#[cfg(test)]
mod tests;
