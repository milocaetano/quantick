//! The paper desk and account a tab trades on, and the decisions that join
//! them.
//!
//! `quantick_paper` owns both halves: the [`Desk`] decides what the ticket
//! says and what a chart gesture aims, the [`PaperAccount`] places, fills,
//! sizes and journals. What sits between them is per tab and was the
//! window's: a market press resolves the ticket's offsets before the account
//! sizes the entry, a reversal takes the side from the account and the
//! protection from the ticket, a symbol switch retargets the journal and
//! moves the ruler with it, a rebuilt timeline flattens the account and
//! empties the hand. [`TabPaper`] holds the pair and makes those moves, so a
//! test drives a tab's trading without a window.
//!
//! The account is held as `A`, anything that lends a [`PaperAccount`]: the
//! account itself here and in the tests, the window's host — which keeps the
//! report and the export threads beside it — in the app. Every decision below
//! reaches only the borrowed account, so the host's extras never change what
//! a press does. Told nothing, reading nothing: no environment, file, thread
//! or clock.

use std::borrow::{Borrow, BorrowMut};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Instant;

use quantick_chart::flow_geometry::FlowRect;
use quantick_chart::geometry::PriceScale;
use quantick_chart::state::ChartState;
use quantick_chart_interaction::pane::LockMarkPick;
use quantick_engine::{Side, Trade};
#[cfg(any(test, feature = "test-support"))]
use quantick_paper::account::SCRIPT_LOCK;
use quantick_paper::account::{AccountEnv, AccountNotice, TimelineReset, ToastKind};
use quantick_paper::desk::geometry::{self, Bounds, Point};
use quantick_paper::desk::{CmdTradingSettings, Desk, PriceAxis, TradeBar};
use quantick_paper::format::PositionSummary;
#[cfg(any(test, feature = "test-support"))]
use quantick_paper::plugin_api::notices::{Level, Message};
use quantick_paper::plugin_api::notices::{Reply, YesNo};
use quantick_paper::risk_sizing::RiskState;
use quantick_paper::route::Route;
use quantick_paper::trading_lock::{LockHandle, LockMarks};
use quantick_paper::{PaperAccount, PaperError};
#[cfg(any(feature = "harness", feature = "test-support", test))]
use quantick_paper::{account::CaptureOrders, desk::CmdPreviewForce};
use quantick_trading::{Bracket, ClosedTrade, Command, EntryKind, Order, VenueEvent};
use rust_decimal::Decimal;

use crate::lock_notices::LockNotices;
use crate::lock_watch::counting::{ChartLocks, CountingLocks, StandingAnswer};

#[path = "paper_command.rs"]
mod command;
#[path = "paper_gate.rs"]
mod gate;
#[path = "paper_settings.rs"]
mod settings;
#[path = "paper_wire.rs"]
mod wire;

pub use command::{NOTHING_TO_REVERSE, TradeCommand, TradeOutcome, TradeRefusal};
pub use settings::{
    SharedChange, SharedSettings, journal_scope, record_trades_dir, rereads_journal, share_pending,
};
pub use wire::{
    BRACKET_EVENT_KIND, BREAKEVEN_OR_STOP, BracketInput, CANCEL_ALL_EVENT_KIND, CANCEL_EVENT_KIND,
    CLOSE_EVENT_KIND, CLOSE_QUANTITY_NOT_POSITIVE, CancelAllInput, CancelInput, ClosePositionInput,
    FLATTEN_EVENT_KIND, FlattenInput, LADDER_NAMES_BOTH, NOTHING_TO_CHANGE, NOTHING_TO_PROTECT,
    PLACE_EVENT_KIND, PROTECT_EVENT_KIND, PlaceInput, PositionView, ProtectInput,
    REVERSE_EVENT_KIND, ReverseInput, TradeResult, WorkingOrderView,
};

/// The band the order tags, their ✕ and the bracket handles anchor in: the
/// desk's own ([`geometry::tag_band`]), ending where a tag's own right edge meets the
/// band a closed axis of `scale` is scaled from. Paint and press both ask this with
/// the same `candles` and `plot`.
#[must_use]
pub fn order_tag_band(candles: FlowRect, plot: FlowRect, scale: Option<&PriceScale>) -> FlowRect {
    let clear = scale.map_or(plot.right, |scale| {
        // Candles ending short of the plot end at the trail's column: tags clear its zone too.
        let held = candles.width() >= geometry::TAG_GAP_PX + geometry::TAG_BUTTON_PX;
        let end = if held { candles.right } else { plot.right };
        scale.clear_right(plot.with_right(plot.right.min(end)))
    });
    let plot = plot.with_right(plot.right.min(clear + geometry::TAG_GAP_PX));
    let desk = |rect: FlowRect| {
        let min = Point::new(rect.left, rect.top);
        Bounds::from_min_max(min, Point::new(rect.right, rect.bottom))
    };
    let band = geometry::tag_band(desk(candles.intersect(plot)), desk(plot));
    FlowRect {
        left: band.left(),
        top: band.top(),
        right: band.right(),
        bottom: band.bottom(),
    }
}

/// The chart's scale, as the desk's price axis: the one price-to-pixel law,
/// lent rather than copied.
pub struct Axis<'a>(pub &'a PriceScale);

impl PriceAxis for Axis<'_> {
    fn y(&self, price: f64) -> f32 {
        self.0.y(price)
    }

    fn price_at(&self, y: f32) -> f64 {
        self.0.price_at(y)
    }

    fn is_inverted(&self) -> bool {
        self.0.is_inverted()
    }
}

/// What a rebuilt timeline says when it flattened a position.
pub(crate) const RESET_POSITION_TOAST: &str =
    "SIM position flattened - the timeline was rebuilt under it.";
/// What a rebuilt timeline says when it swept resting orders.
pub(crate) const RESET_ORDERS_TOAST: &str =
    "SIM orders cancelled - the timeline was rebuilt under them.";

/// What a rebuilt timeline says: the flatten before the sweep, and nothing
/// while a could-not-save warning waits in the outbox.
pub(crate) fn reset_toast(reset: TimelineReset) -> Option<&'static str> {
    if !reset.all_saved {
        None
    } else if reset.had_position {
        Some(RESET_POSITION_TOAST)
    } else if reset.had_orders {
        Some(RESET_ORDERS_TOAST)
    } else {
        None
    }
}

/// The marks plugins drew for one tab: the symbol they were read on, what they
/// were read for, when, and the marks.
pub type PluginMarks = (String, String, Option<Instant>, Rc<Vec<serde_json::Value>>);

/// One tab's paper trading: the desk and the account it trades on.
/// See the module docs.
#[derive(Debug)]
pub struct TabPaper<A = PaperAccount> {
    /// The deciding half of the ticket and the chart gesture: what was
    /// typed, how far the ruler stands, what is aimed, armed and grabbed.
    pub desk: Desk,
    /// The money path, as its host holds it.
    pub(crate) account: A,
    /// Why new entries pause, while the chart is out of sync with its feed;
    /// told by the host every observation (`Self::set_trade_gate`).
    gate: Option<quantick_sources::sync::Desync>,
    /// The shared settings this tab's own surfaces changed, oldest first and
    /// each once, until the host fans them out (`Self::take_shared`).
    shared: Vec<SharedChange>,
    /// The counting lock scripts its orders are asked about, once there are any.
    locks: Option<Rc<ChartLocks>>,
    /// What lock scripts said of its orders, for the strip on the chart.
    notices: LockNotices,
    /// The chart whose hand sent an order since the last [`Self::settle_lock_words`].
    sent_from: Option<usize>,
    /// The marks plugins put on this tab's price axis: another market's panes
    /// show none of them.
    pub plugin_marks: PluginMarks,
    /// A capture run's resting orders, rested on the first print that has a
    /// mark (`Self::on_trade`); `None` once they rest.
    #[cfg(any(feature = "harness", feature = "test-support", test))]
    capture_orders: Option<CaptureOrders>,
}

/// The values a capture run's launch hooks carry, read by the host from its
/// environment and told here, so the staging is decided without a window.
/// Each field names the hook whose value it is; why each exists is
/// its `declare_hooks!` row's.
#[cfg(any(feature = "harness", feature = "test-support", test))]
#[derive(Debug, Clone, Copy, Default)]
pub struct CaptureHooks<'a> {
    /// `QUANTICK_CMD_PREVIEW`: `buy`/`sell`, optionally `@<0..1>`.
    pub cmd_preview: Option<&'a str>,
    /// `QUANTICK_PAPER_ORDER_HOVER=1`: every tag opens with no pointer.
    pub order_hover: bool,
    /// `QUANTICK_PAPER_ORDERS`: the rungs to rest on the first mark.
    pub orders: Option<&'a str>,
    /// `QUANTICK_PAPER_ORDER_BRACKET=1`: each rung carries a stop and target.
    pub bracket: bool,
    /// `QUANTICK_PAPER_STRATEGY_EDITOR=1`: the strategy editor opens.
    pub strategy_editor: bool,
    /// `QUANTICK_PAPER_RULER_TICKS`: where the ruler stands, clamped.
    pub ruler_ticks: Option<&'a str>,
}

impl<A> TabPaper<A> {
    /// The account, as its host holds it.
    pub fn account(&self) -> &A {
        &self.account
    }

    /// The account, as its host holds it, mutably.
    pub fn account_mut(&mut self) -> &mut A {
        &mut self.account
    }

    /// The desk and the account at once, for a surface that edits one
    /// beside the other.
    pub fn desk_and_account(&mut self) -> (&mut Desk, &mut A) {
        (&mut self.desk, &mut self.account)
    }

    /// The hand sends an order from the chart at `pane`, whichever has the focus.
    pub fn sends_from(&mut self, pane: usize) {
        self.sent_from = Some(pane);
    }

    /// The chart that did, once.
    pub fn take_sent_from(&mut self) -> Option<usize> {
        self.sent_from.take()
    }

    /// What the strip on the chart shows.
    #[must_use]
    pub const fn lock_notices(&self) -> &LockNotices {
        &self.notices
    }
}

impl<A: BorrowMut<PaperAccount>> TabPaper<A> {
    /// A tab trading on `account`, with a fresh desk.
    #[must_use]
    pub fn new(account: A) -> Self {
        Self {
            desk: Desk::default(),
            account,
            gate: None,
            shared: Vec::new(),
            locks: None,
            notices: LockNotices::default(),
            sent_from: None,
            plugin_marks: Default::default(),
            #[cfg(any(feature = "harness", feature = "test-support", test))]
            capture_orders: None,
        }
    }

    /// Where the lock's price-axis marks stand on this tab.
    #[must_use]
    pub fn lock_marks(&self) -> Option<LockMarks> {
        let account = self.core();
        account.lock_marks(self.desk.entry_quantity(account))
    }

    /// Apply one choice of how the marks draw, and queue it for every tab and
    /// the sidecar.
    pub fn pick_lock_mark(&mut self, pick: LockMarkPick) {
        let mut display = self.core().lock_mark();
        match pick {
            LockMarkPick::LockDashed(on) => display.lock_dashed = on,
            LockMarkPick::BreakEven(on) => display.break_even = on,
            LockMarkPick::BreakEvenDashed(on) => display.break_even_dashed = on,
        }
        self.core_mut().set_lock_mark(display);
        self.share_later(SharedChange::LockMark);
    }

    /// Have this tab's orders asked about at `locks` from here on.
    pub fn count_with(&mut self, locks: &Rc<CountingLocks>) {
        if self.locks.is_none() {
            let chart = Rc::new(locks.chart());
            let account = self.account.borrow_mut();
            account.set_order_locks(Some(Rc::clone(&chart) as _));
            self.locks = Some(chart);
        }
    }

    /// The flow chart holds `state` now: what the counting locks read bars from.
    pub fn tell_locks(&self, state: &ChartState) {
        if let Some(locks) = self.locks.as_ref().filter(|locks| !locks.idle()) {
            let account = self.account.borrow();
            let step = account.symbol_money().map(|money| money.size_step);
            locks.tell(account.symbol(), step, account.lock_on(Route::Sim), state);
        }
    }

    /// [`Self::tell_locks`] for one print of a tick: no lock is looked up unless
    /// the list changed.
    pub fn tell_locks_print(&self, state: &ChartState) {
        let Some(locks) = &self.locks else {
            return;
        };
        if locks.out_of_date() {
            self.tell_locks(state);
        } else if locks.told() {
            let account = self.account.borrow();
            let step = account.symbol_money().map(|money| money.size_step);
            locks.hold(account.symbol(), step, account.lock_on(Route::Sim), state);
        }
    }

    /// Ask the counting locks what stands against any entry here, once a look is
    /// due: call it each tick for the chart in view, after [`Self::tell_locks`].
    pub fn ask_standing(&self) {
        let account = self.account.borrow();
        if let (Some(locks), Some(day)) = (&self.locks, account.lock_on(Route::Sim)) {
            locks.look(day, || account.standing_question());
        }
    }

    /// This chart's place at the counting locks, and the day its simulator
    /// answers to.
    #[must_use]
    pub fn counted_at(&self) -> Option<(Rc<ChartLocks>, LockHandle)> {
        let day = self.account.borrow().lock_on(Route::Sim)?.clone();
        Some((Rc::clone(self.locks.as_ref()?), day))
    }

    /// Each lock asked [`Self::ask_standing`] by its row, and what it said;
    /// `None`, nothing yet.
    #[must_use]
    pub fn scripts_standing(&self) -> Vec<(String, Option<StandingAnswer>)> {
        let account = self.account.borrow();
        let locks = self.locks.as_ref().filter(|_| account.asks_beside());
        let said = (locks.zip(account.lock_on(Route::Sim))).map(|(locks, day)| locks.stood(day));
        (said.into_iter().flatten())
            .map(|(lock, said)| (lock.saved.id.clone(), said))
            .collect()
    }

    /// Stage a capture run's hooks over the fresh desk. A value a hook
    /// cannot read is refused and said in the log, never guessed.
    #[cfg(any(feature = "harness", feature = "test-support", test))]
    pub fn stage_capture(&mut self, hooks: CaptureHooks<'_>) {
        self.desk.gesture.cmd_preview_force = hooks.cmd_preview.and_then(|value| {
            let force = CmdPreviewForce::parse(value);
            if force.is_none() {
                tracing::warn!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "CMD_PREVIEW_AUTOSTART_UNKNOWN",
                    value = %value,
                    "QUANTICK_CMD_PREVIEW wants `buy` or `sell`, optionally `@<0..1>`"
                );
            }
            force
        });
        self.desk.gesture.order_hover_force = hooks.order_hover;
        self.capture_orders = hooks
            .orders
            .and_then(|value| CaptureOrders::parse(value, hooks.bracket));
        self.desk.strategy_editor.open = hooks.strategy_editor;
        let notches = hooks
            .ruler_ticks
            .and_then(|value| value.trim().parse().ok());
        self.desk.ruler.set_ticks(notches.unwrap_or(0));
    }

    fn core(&self) -> &PaperAccount {
        self.account.borrow()
    }

    fn core_mut(&mut self) -> &mut PaperAccount {
        self.account.borrow_mut()
    }

    /// Everything the account needs from the ticket for one call; see
    /// [`Desk::account_env`].
    #[must_use]
    pub fn account_env(&self, side: Side, price: Decimal) -> AccountEnv {
        self.desk.account_env(self.core(), side, price)
    }

    /// The bracket the ticket's offsets describe, or `None` with the
    /// complaint about the text that does not parse posted as the toast.
    pub fn parse_bracket(&mut self, side: Side, reference: Decimal) -> Option<Bracket> {
        match self
            .desk
            .typed_bracket(self.account.borrow(), side, reference)
        {
            Ok(bracket) => Some(bracket),
            Err(message) => {
                self.show_toast(message.to_string());
                None
            }
        }
    }

    /// Post an acknowledgement for the window to show. Newest wins: the
    /// account holds one slot, and the host drains it into the one surface
    /// that owns the clock and the position.
    pub fn show_toast(&mut self, message: String) {
        self.core_mut().set_toast(message);
    }

    /// The trading lock's close that did not go through, once.
    pub fn take_lock_close(&mut self) -> Option<quantick_paper::account::LockCloseNotice> {
        self.core_mut().take_lock_close()
    }

    /// The broker positions no lock watches now, once per change.
    pub fn take_unwatched(&mut self) -> Option<quantick_paper::route::UnwatchedNotice> {
        self.core_mut().take_unwatched()
    }

    /// Take the acknowledgement waiting to be shown, once.
    pub fn take_notice(&mut self) -> Option<AccountNotice> {
        self.core_mut().take_notice()
    }

    /// Take what lock scripts said and asked about this chart's orders, now that it
    /// is `now`, `wall_ms` in UTC. `shown`, the trader sees them on the chart with
    /// that id: its strip says it. Else the strongest, the newest of them, becomes the toast of a chart
    /// in the background. A question stands either way, and runs out of time.
    pub fn settle_lock_words(&mut self, now: Instant, wall_ms: i64, shown: Option<u64>) {
        let account: &mut PaperAccount = self.account.borrow_mut();
        let words = account.take_lock_words();
        let asks = account.take_lock_asks();
        let day = account.trading_lock();
        let ended = self.notices.tick(&about(account), day, now);
        self.notices.from_chart(shown);
        for asks in asks {
            let (lock, id) = (asks.by.clone(), asks.id.clone());
            if !self.notices.ask(asks, now) {
                tracing::info!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "LOCK_QUESTION_NOT_SHOWN",
                    lock,
                    id,
                    "another question stands, or this one was asked within a minute"
                );
            }
        }
        if shown.is_some() {
            for message in words {
                self.notices.hear(message, now, wall_ms);
            }
        } else if let Some(message) = words.into_iter().max_by_key(|word| word.level) {
            account.set_toast(format!("{}: {}", account.route_kind().word(), message.text));
        }
        if let Some((asked, day)) = ended {
            self.lock_question_ended(&asked, Reply::None, &day);
        }
    }

    /// The trader answers `reply` to the question `id` on this chart: a yes does at
    /// once what the question says, on the account the chart trades, and no answer
    /// sends an order.
    ///
    /// # Errors
    ///
    /// No such question stands, or the day cannot be locked; nothing changed then.
    pub fn answer_lock_question(&mut self, id: &str, reply: Reply) -> Result<(), PaperError> {
        let about = about(self.core());
        let Some((asked, day)) = self.notices.take_question(id, &about) else {
            return Err(PaperError::refused(format!(
                "no lock asks '{id}' on this chart now"
            )));
        };
        let done = match reply {
            Reply::Yes => day.tighten(self.core().lock_at(), asked.on_yes),
            Reply::No | Reply::None => Ok(()),
        };
        let reply = if done.is_ok() { reply } else { Reply::None };
        self.lock_question_ended(&asked, reply, &day);
        done
    }

    fn lock_question_ended(&self, asked: &YesNo, reply: Reply, day: &LockHandle) {
        tracing::info!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "LOCK_QUESTION_ANSWERED",
            lock = asked.by,
            id = asked.id,
            answer = reply.id(),
            on_yes = %asked.on_yes,
            "a lock script's question ended"
        );
        if let Some(locks) = &self.locks {
            locks.replied(asked, reply, day);
        }
    }

    /// Have a lock ask `asks` now, for a test of what paints it.
    #[cfg(any(test, feature = "test-support"))]
    pub fn ask_on_strip(&mut self, asks: YesNo, now: Instant) -> bool {
        self.notices.ask(asks, now)
    }

    /// Have the strip say that a lock script refused, in the words `text`, for a
    /// test of what paints it.
    #[cfg(any(test, feature = "test-support"))]
    pub fn say_on_strip(&mut self, text: &str, now: Instant) {
        let message = Message {
            from: SCRIPT_LOCK.name,
            text: text.to_owned(),
            level: Level::Block,
        };
        self.notices.hear(message, now, 0);
    }

    /// The words of [`Self::take_notice`] alone, for a test.
    #[cfg(any(test, feature = "test-support"))]
    pub fn take_toast(&mut self) -> Option<String> {
        self.take_notice().map(|notice| notice.words)
    }

    /// The window painted `words` as a toast of `kind`.
    pub fn toast_painted(&mut self, kind: ToastKind, words: &str) {
        self.core_mut().toast_painted(kind, words);
    }

    /// Rest a limit/stop entry at `raw_price` with the ticket's quantity
    /// and offsets; answers whether the simulator accepted it, and toasts
    /// the ticket's complaint when an offset does not parse.
    pub fn place_resting(&mut self, side: Side, kind: EntryKind, raw_price: f64) -> bool {
        if self.pauses_ticket_entry(side) {
            return false;
        }
        let Self { desk, account, .. } = self;
        match desk.place_resting(account.borrow_mut(), side, kind, raw_price) {
            Ok(placed) => placed,
            Err(message) => {
                self.show_toast(message.to_string());
                false
            }
        }
    }

    /// Walk the typed quantity by `notches` of the instrument's own size
    /// step, never below its minimum; see `Ticket::step_quantity`.
    pub fn step_quantity(&mut self, notches: Decimal) {
        let (unit, floor) = self
            .core()
            .symbol_money()
            .map_or((Decimal::ONE, Decimal::ONE), |money| {
                (money.size_step, money.min_size)
            });
        self.desk.ticket.step_quantity(notches, unit, floor);
    }

    /// What pressing this side's entry would do to the open position —
    /// `SELL 1 (closes)`, `SELL 5 (reverses to short 4)`.
    #[must_use]
    pub fn entry_label(&self, side: Side) -> String {
        self.desk.entry_label(self.core(), side)
    }

    /// The quantity and protective offsets an entry press will use.
    #[must_use]
    pub fn entry_hover(&self, side: Side) -> String {
        self.desk.entry_hover(self.core(), side)
    }

    /// The ticket's own pair; see `Desk::ticket_bar`.
    #[must_use]
    pub fn ticket_bar(&self) -> TradeBar {
        self.desk.ticket_bar(self.core())
    }

    /// The toolbar TRADE group's words, from one risk read.
    #[must_use]
    pub fn trade_bar(&self, reverse_key: &str) -> TradeBar {
        self.desk.trade_bar(self.core(), reverse_key)
    }

    /// What the open position's buttons may do now: one answer for the
    /// toolbar, the Trading panel and the chart HUD.
    #[must_use]
    pub fn position_actions(&self) -> quantick_paper::desk::PositionActions {
        self.desk.position_actions(self.core())
    }

    /// Whether a chart gesture is in the hand — a line being dragged, a leg
    /// being pulled — so the host keeps it with the pane that started it.
    #[must_use]
    pub fn gesture_active(&self) -> bool {
        self.desk.gesture.active()
    }

    /// Whether an open label under `pointer`, or the line in the hand, stands where
    /// a closed axis of `scale` would write the pointer's price. That label reads
    /// its own price and holds the cancel mark, so the pointer's tag stands aside.
    /// `tags` is the band the labels anchor in ([`order_tag_band`]).
    #[must_use]
    pub fn label_takes_pointer_price(
        &self,
        pointer: [f32; 2],
        tags: FlowRect,
        scale: &PriceScale,
    ) -> bool {
        let gesture = &self.desk.gesture;
        let [x, y] = pointer;
        let min = Point::new(tags.left, tags.top);
        let tags = Bounds::from_min_max(min, Point::new(tags.right, tags.bottom));
        scale.inside_tags().is_some()
            && gesture.label_reads_price(self.core(), Point::new(x, y), tags, &Axis(scale))
    }

    /// Whether the ruler spent this frame's wheel travel: one wheel, one
    /// meaning at a time.
    #[must_use]
    pub fn consumed_scroll(&self) -> bool {
        self.desk.gesture.scroll_consumed
    }

    /// Whether an aim is on screen this frame.
    #[must_use]
    pub fn aiming(&self) -> bool {
        self.desk.gesture.cmd_preview.is_some()
    }

    /// Whether the trader's hand aims an order with a held key, or has a
    /// click armed to place one.
    #[must_use]
    pub fn order_in_hand(&self) -> bool {
        self.desk.gesture.real_aim() || self.desk.armed.is_some()
    }

    /// Feed one live print through the simulator and act on what it did.
    pub fn on_trade(&mut self, trade: &Trade) {
        self.tape_arrived();
        self.core_mut().on_trade(trade);
        #[cfg(any(feature = "harness", feature = "test-support", test))]
        if let Some(orders) = self.capture_orders
            && self.core_mut().rest_capture_orders(orders)
        {
            self.capture_orders = None;
        }
    }

    /// The time, before a drain ([`PaperAccount::tell_broker_time`]).
    pub fn tell_broker_time(&mut self, now_ms: i64) {
        self.core_mut().tell_broker_time(now_ms);
    }

    /// Seed the mark from a print without trading on it.
    pub fn seed(&mut self, trade: &Trade) {
        self.core_mut().seed(trade);
    }

    /// A market order using the ticket's quantity and offsets;
    /// [`TradeCommand::Market`].
    pub fn market(&mut self, side: Side) {
        self.send(TradeCommand::Market { side });
    }

    /// Flip the open position: one market order for twice its size;
    /// [`TradeCommand::Reverse`].
    pub fn reverse_position(&mut self) {
        self.send(TradeCommand::Reverse);
    }

    /// Close everything, now; [`TradeCommand::Flatten`]. Named on the tab as
    /// well as on the account because `Iterator::flatten` otherwise wins
    /// method resolution on a bare `.flatten()`.
    pub fn flatten(&mut self) {
        self.send(TradeCommand::Flatten);
    }

    /// Close the open position at the market; [`TradeCommand::Close`].
    pub fn close_position(&mut self) {
        self.send(TradeCommand::Close);
    }

    /// The source rebuilt its timeline (replay seek, feed/symbol switch,
    /// restart): the account sweeps, flattens at the last mark and journals
    /// it, the hand empties, and the toast says so — never silently.
    pub fn on_timeline_reset(&mut self) {
        let reset = self.core_mut().reset_timeline();
        self.desk.reset_timeline();
        if let Some(toast) = reset_toast(reset) {
            self.core_mut().set_toast(toast.to_owned());
        }
    }

    /// Follow the tab's symbol: the journal retargets and the ruler moves
    /// with the instrument. Answers whether anything changed, for a host
    /// with state of its own keyed by the symbol.
    pub fn set_symbol(&mut self, symbol: &str) -> bool {
        let Some(arriving) = self.core_mut().set_symbol(symbol) else {
            return false;
        };
        self.desk.gesture.entry_press = None;
        self.desk.ruler.follow_symbol(symbol, arriving);
        true
    }

    /// Put the ruler at `notches`, clamped to what the wheel can reach, and
    /// answer with where it landed — the named form of rolling the wheel.
    pub fn set_ruler_ticks(&mut self, notches: u32) -> u32 {
        self.desk.ruler.set_ticks(notches)
    }

    /// How far the ruler stands from the aim, in ticks; zero when it is off.
    #[must_use]
    pub fn ruler_ticks(&self) -> u32 {
        self.desk.ruler.notches
    }

    /// Clear the ruler, so the next aim starts from the entry again.
    pub fn clear_ruler(&mut self) -> bool {
        self.desk.ruler.clear()
    }

    /// Every step the trader has named, by symbol, for the host to persist.
    #[must_use]
    pub fn ruler_steps(&self) -> &BTreeMap<String, Decimal> {
        &self.desk.ruler.steps
    }

    /// Replace the remembered steps wholesale, as the host restores them.
    pub fn set_ruler_steps(&mut self, steps: BTreeMap<String, Decimal>) {
        let Self { desk, account, .. } = self;
        desk.ruler
            .set_steps(steps, Borrow::<PaperAccount>::borrow(account).symbol());
    }

    /// Install cmd-trading settings — the host's fan-out on boot and on a
    /// change made in any tab.
    pub fn set_cmd_trading(&mut self, settings: CmdTradingSettings) {
        self.desk.set_cmd_trading(settings);
    }

    /// The cmd-trading settings, for the host to persist.
    #[must_use]
    pub fn cmd_trading(&self) -> CmdTradingSettings {
        self.desk.cmd_trading
    }

    /// Drop the frame's aim, so a stale line never keeps painting.
    pub fn clear_cmd_preview(&mut self) {
        self.desk.gesture.cmd_preview = None;
    }

    pub fn marked(&self) -> bool {
        self.desk.gesture.marks.took
    }

    pub fn axis_scales(&mut self, scales: bool, dragged: bool) -> bool {
        if scales && dragged {
            self.desk.gesture.marks.drop_hand();
        }
        scales && !self.marked()
    }

    /// Something else took the hand: the aim goes, and a press on an entry
    /// with it, so its release sends nothing.
    pub fn stand_down(&mut self) {
        self.clear_cmd_preview();
        self.desk.gesture.entry_press = None;
        self.desk.gesture.marks.drop_hand();
    }

    /// What the risk per trade says about the entry the aim is holding.
    #[must_use]
    pub fn risk_state(&self, side: Side, reference: Decimal) -> RiskState {
        self.core()
            .risk_state(side, reference, &self.account_env(side, reference))
    }

    /// The risk read the control plane and the ticket's own line share,
    /// and whether it blocks an entry.
    #[must_use]
    pub fn risk_report(&self) -> (RiskState, bool) {
        self.desk.risk_report(self.core())
    }

    /// The bracket an armed entry would carry, at this size.
    #[must_use]
    pub fn armed_bracket(&self, side: Side, reference: Decimal, quantity: Decimal) -> Bracket {
        self.core().armed_bracket(
            side,
            reference,
            quantity,
            &self.account_env(side, reference),
        )
    }

    /// The status cell's text and its sign, or `None` while flat.
    #[must_use]
    pub fn status_cell(&self) -> Option<(String, std::cmp::Ordering)> {
        self.core().status_cell()
    }

    /// The open position, as the desk's surfaces summarise it.
    #[must_use]
    pub fn position_summary(&self) -> Option<PositionSummary> {
        self.core().position_summary()
    }

    /// Whether the account holds no position.
    #[must_use]
    pub fn is_flat(&self) -> bool {
        self.core().is_flat()
    }

    /// The last mark price, if the account has seen a print.
    #[must_use]
    pub fn mark_price(&self) -> Option<Decimal> {
        self.core().mark_price()
    }

    /// This session's closed round trips, oldest first.
    #[must_use]
    pub fn session_trades(&self) -> &[ClosedTrade] {
        self.core().session_trades()
    }

    /// The resting entry orders, in placement order.
    #[must_use]
    pub fn working_orders(&self) -> &[Order] {
        self.core().working_orders()
    }
}

/// The tab's account as the strategy runner reaches it: commands go in
/// through the funnel every strategy command takes, and the flat gate is the
/// account's own.
impl<A: BorrowMut<PaperAccount>> quantick_strategy::runner::StrategyPort for TabPaper<A> {
    fn apply(&mut self, command: Command) -> Vec<VenueEvent> {
        if let Some(refused) = self.strategy_refusal(&command) {
            return refused;
        }
        self.core_mut().apply_strategy_command(command)
    }

    fn is_flat(&self) -> bool {
        self.core().is_flat()
    }

    /// The quantity typed on the ticket, while fixed risk is off. With it
    /// on, the ticket sizes by its own stop, which a script's order does not
    /// carry, so there is no size to lend and the script's entry holds.
    fn ticket_quantity(&self) -> Option<Decimal> {
        let (risk, _) = self.desk.risk_report(self.core());
        if !matches!(risk, RiskState::Off) {
            return None;
        }
        self.desk.ticket.quantity_preview()
    }
}

/// What the strip's words and question are about: the market, and the account.
fn about(account: &PaperAccount) -> String {
    format!("{} {}", account.route_kind().word(), account.symbol())
}
