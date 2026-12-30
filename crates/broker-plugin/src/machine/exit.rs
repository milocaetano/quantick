//! Exits: a close, a flatten, and the closing half of a reverse.
//!
//! One leaves at a time per symbol and account. [`SentExit`] holds each until it
//! is *finished*, by three steps in this order:
//!
//! 1. it was answered: a flatten by its result, a close by its order's report;
//! 2. none of its orders can trade any more;
//! 3. a complete snapshot, asked for after that, stated the position. One the
//!    plugin only inferred does not count.
//!
//! While one here is unfinished, the next press waits, and only one does. It goes
//! when none is unfinished, or [`super::WAIT_MS`] after the latest was sent, with a
//! notice. Nothing is sent a second time by itself: another press is another exit,
//! under a new number.
//!
//! A close is sized when it leaves, and never takes what an earlier one may still
//! take, unless a hand read the warning about that one and pressed again. A flatten
//! has no size: the plugin leaves out what an earlier close covers, for 12 s.
//!
//! A flatten is also a row among the orders, under its request number. So it is
//! in doubt by the rule of any order, 6 s after it was sent or when its session
//! ends, and entries wait from the send until it is finished or the trader
//! acknowledged it.
//!
//! What was not carried out is a line of the reconcile report ([`Unsent`]) until the
//! next exit there leaves, the position is proven flat, or the trader acknowledges it.
//!
//! No gate of an entry is asked here.

use quantick_engine::Side;
use quantick_plugin_protocol::{
    self as wire, AccountName, HostToPluginMsg, OrderReport, OrderStatus, RefusalReason,
};
use quantick_trading::reconcile::{Mismatch, MismatchKind};
use quantick_trading::{
    CloseAmount, EntryKind, LinkState, OrderId, OrderIntent, TradeOrigin, VenueEvent, VenueNotice,
    VenueRequest,
};
use rust_decimal::Decimal;

use super::orders::{FLATTEN_ROW, Place, Stage, Tracked, tag_of};
use super::{PluginCore, refusal, said_why, waited};

pub const NOTHING_SENT: &str = "NOTHING WAS CLOSED and no order was cancelled: the execution plugin does not answer - do both at the broker's own terminal";
pub const SESSION_ENDING: &str = "NOTHING WAS CLOSED and no order was cancelled, as nothing was sent: the session with the execution plugin is ending - press again once the link is back, or do both at the broker's own terminal";
pub const NO_ACCOUNT_TO_CLOSE: &str = "NOTHING WAS CLOSED and no order was cancelled: the plugin has not named its account in a way that can be read - do both at the broker's own terminal";
pub const UNMAPPED_EXIT: &str = "NOTHING WAS CLOSED and no order was cancelled: this chart's symbol is not in the plugin's symbol map - do both at the broker's own terminal";
pub const CLOSE_UNKNOWN: &str = "NOTHING WAS CLOSED: the position is not known now - flatten instead, or close it at the broker's own terminal";
pub const CLOSE_FLAT: &str = "NOTHING WAS CLOSED: there is no open position";
pub const CLOSE_INFERRED_FLAT: &str = "NOTHING WAS CLOSED: the plugin infers that nothing is open, and the broker has not said so - check the broker's own terminal";
pub const CLOSE_SETTLING: &str = "NOTHING WAS CLOSED: a fill may have closed the position already - look at it again in a second";
pub const CLOSE_TURNED: &str =
    "NOTHING WAS CLOSED: the position is on the other side now than when this was pressed";
pub const CLOSE_COVERED: &str = "NOTHING WAS CLOSED: an earlier close may still take all of it - if the position stays open, close it again";
pub const CLOSE_NOT_SENT: &str =
    "NOTHING WAS CLOSED: this close does not fit the plugin's rules, so it was not sent";
pub const EXIT_ALREADY: &str = "an exit is already on its way";
pub const REVERSE_CUT: &str = "only the closing half of the reverse goes out - the opening half was NOT sent, press it again once the position is closed";
pub const FLATTEN_BLIND: &str = "THE POSITION MAY STAY OPEN WITHOUT ITS STOP: the broker has not stated it, so this flatten cancels the orders and may close nothing - check the broker's own terminal";
pub const FLATTEN_COVERED: &str = "an earlier close is still on its way and may finish it; if the position is still open in 12 s, press Flatten again, or close it at the broker's terminal";
pub const FLATTEN_RUNS: &str = "a flatten is on its way - entries wait until the position was read after it, and an acknowledgement until it is answered";
const MAY_BE_OPEN: &str = "THE POSITION MAY STILL BE OPEN, and its stop may be gone";
pub(super) const FLATTEN_LOST: &str = "THE POSITION MAY STILL BE OPEN, and its stop may be gone: no answer came to the flatten, or the broker has not stated the position since";

const CLOSE_LOST: &str =
    "THE POSITION MAY STILL BE OPEN: no answer came to the close - check the broker's own terminal";

/// What was pressed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Exit {
    Flatten,
    Close(Close),
}

/// The whole position, unless it says less.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Close {
    most: Option<Decimal>,
    /// Of a reverse: a position on this side only.
    of: Option<Side>,
    /// The closes in doubt that this one leaves nothing to.
    pub(super) beside: Vec<String>,
}

impl Close {
    pub(super) fn of(amount: CloseAmount) -> Self {
        let most = match amount {
            CloseAmount::All => None,
            CloseAmount::Partial(most) => Some(most),
        };
        Self {
            most,
            ..Self::default()
        }
    }
}

/// The one exit that waits, and the hand that pressed it, if one did.
#[derive(Debug)]
pub(super) struct Waiting {
    exit: Exit,
    pub(super) hand: Option<TradeOrigin>,
}

/// One exit that was sent. See the module doc.
#[derive(Debug, Clone)]
pub(super) struct SentExit {
    /// Its row among the orders: the close itself, or the flatten's request.
    id: OrderId,
    sent_ms: i64,
    /// Of a flatten.
    request: Option<u64>,
    answered: bool,
    /// Steps 1 and 2 are done, and a snapshot asked for above this number does
    /// the third.
    over_at: Option<u64>,
    finished: bool,
}

impl SentExit {
    /// Whether it was answered and none of its orders can trade any more.
    pub(super) fn is_over(&self) -> bool {
        self.over_at.is_some()
    }

    pub(super) fn is_flatten(&self, row: OrderId) -> bool {
        self.id == row && self.request.is_some()
    }
}

/// An exit that was not carried out, or not to its end.
#[derive(Debug)]
pub(super) struct Unsent {
    at: Place,
    said: String,
    /// A flatten: it may have cancelled a stop.
    cancels: bool,
    /// It names orders left at the broker, so a flat position does not end it.
    left: bool,
}

impl Unsent {
    /// Whether it says `sentence` and nothing else.
    pub(super) fn says(&self, sentence: &str) -> bool {
        self.said == sentence
    }

    /// Whether it is of `place`, or of the time before its account was named.
    fn is_of(&self, place: &Place) -> bool {
        self.at.1 == place.1 && (self.at.0 == place.0 || self.at.0.is_none())
    }
}

impl PluginCore {
    // --- pressed ----------------------------------------------------------

    pub fn close(&mut self, amount: CloseAmount) -> Vec<VenueEvent> {
        self.press(Exit::Close(Close::of(amount)), None)
    }

    pub fn flatten(&mut self) -> Vec<VenueEvent> {
        let events = self.pressed_flatten();
        self.warned(events)
    }

    fn pressed_flatten(&mut self) -> Vec<VenueEvent> {
        self.press(Exit::Flatten, None)
    }

    /// Send `exit`, or let it wait for the one before it.
    pub(super) fn press(&mut self, exit: Exit, hand: Option<&TradeOrigin>) -> Vec<VenueEvent> {
        let waits = self.waiting.as_ref().map(|waiting| &waiting.exit);
        if waits.is_some_and(|waits| *waits == Exit::Flatten || exit != Exit::Flatten) {
            return Self::blocked(EXIT_ALREADY);
        }
        if waits.is_none() && (!self.must_wait() || self.exit_place().is_err()) {
            return self.press_now(&exit);
        }
        // One in the place of another hand's belongs to neither.
        let its = |hand: &&TradeOrigin| {
            let waiting = self.waiting.as_ref();
            waiting.is_none_or(|waiting| waiting.hand.as_ref() == Some(*hand))
        };
        let hand = hand.filter(its).cloned();
        self.waiting = Some(Waiting { exit, hand });
        vec![VenueEvent::Notice(VenueNotice::ExitWaits)]
    }

    pub(super) fn press_now(&mut self, exit: &Exit) -> Vec<VenueEvent> {
        let mut events = Vec::new();
        self.send_exit(exit, &mut events);
        self.refresh_views();
        events
    }

    /// What `intent` takes off the open position, if it is a market order against it.
    pub(super) fn closing_half(&self, intent: &OrderIntent) -> Option<Decimal> {
        let open = self.book.position()?;
        let against = intent.kind == EntryKind::Market && intent.side != open.side;
        against.then(|| intent.quantity.min(open.quantity))
    }

    /// The closing `half` of `intent`, sent when it may go. The rest never is.
    pub(super) fn cut_reverse(&mut self, intent: &OrderIntent, half: Decimal) -> Vec<VenueEvent> {
        let close = Close {
            most: Some(half),
            of: Some(intent.side.opposite()),
            beside: Vec::new(),
        };
        let mut events = self.press(Exit::Close(close), None);
        if intent.quantity > half && events.iter().all(goes) {
            events.extend(Self::blocked(REVERSE_CUT));
        }
        events
    }

    // --- sent -------------------------------------------------------------

    /// Whether the session was told to end, asked before every act. An exit is
    /// refused then, so that it is in no doubt and can be pressed in the next one.
    pub fn hold_exits(&mut self, hold: bool) {
        self.link_ends = hold;
    }

    /// Whether it was, while it still answers: nothing that needs it leaves then.
    pub(super) fn session_ends(&self) -> bool {
        self.link_ends && self.answers()
    }

    /// The account and the time an exit would leave with.
    pub(super) fn exit_account(&self) -> Result<(AccountName, i64), &'static str> {
        if self.session_ends() {
            return Err(SESSION_ENDING);
        }
        self.account_to_close()
    }

    /// The same, whether or not the session ends. A broker out of the plugin's
    /// reach is no gate: it refuses in 6 s what it cannot carry out.
    pub(super) fn account_to_close(&self) -> Result<(AccountName, i64), &'static str> {
        let session = self.session.as_ref().filter(|_| self.answers());
        let (Some(session), Some(now_ms)) = (session, self.clock) else {
            return Err(NOTHING_SENT);
        };
        let account = self.named.clone().filter(|_| !session.account_refused);
        Ok((account.ok_or(NO_ACCOUNT_TO_CLOSE)?, now_ms))
    }

    /// The same with the contract shown.
    fn exit_place(&self) -> Result<(String, i64), &'static str> {
        let (_, now_ms) = self.exit_account()?;
        let symbol = self.symbol().ok_or(UNMAPPED_EXIT)?;
        Ok((symbol.to_owned(), now_ms))
    }

    /// Send one exit now, once, and say what the trader has to know of it.
    pub(super) fn send_exit(&mut self, exit: &Exit, events: &mut Vec<VenueEvent>) {
        let beside = self.exits_here().next().is_some();
        let sent = match exit {
            Exit::Flatten => self.flatten_here(),
            Exit::Close(close) => self.send_close(close),
        };
        let mut say = |notice| events.push(VenueEvent::Notice(notice));
        match sent {
            Ok(()) => {
                if beside {
                    say(VenueNotice::SecondClose);
                }
                if self.inferred {
                    say(VenueNotice::CloseWhileChanging);
                }
            }
            Err(sentence) => {
                if sentence != CLOSE_FLAT {
                    self.keep(self.place_shown(), sentence.to_owned(), false, false);
                }
                events.extend(Self::blocked(sentence));
            }
        }
    }

    fn flatten_here(&mut self) -> Result<(), &'static str> {
        let (symbol, _) = self.exit_place()?;
        let net = self.booked();
        self.send_flatten(symbol, net)?;
        if !self.is_position_read() || (self.inferred && net.is_zero()) {
            self.keep(self.place_shown(), FLATTEN_BLIND.to_owned(), true, false);
        }
        Ok(())
    }

    /// The only place a flatten is built: its number is drawn here and never again.
    /// `net` is what is open there, as far as known.
    pub(super) fn send_flatten(
        &mut self,
        symbol: String,
        net: Decimal,
    ) -> Result<(), &'static str> {
        let (account, sent_ms) = self.exit_account()?;
        let side = if net < Decimal::ZERO {
            Side::Buy
        } else {
            Side::Sell
        };
        self.owe_no_set(&symbol);
        self.halt.left.remove(&symbol);
        let request = self.take_request(sent_ms);
        let row = self.track(
            format!("{FLATTEN_ROW}{request}"),
            symbol.clone(),
            OrderIntent::market(side, net.abs()),
            wire::OrderRole::Close,
            false,
            Stage::OnItsWay { sent_ms },
        );
        let row = row.ok_or(NO_ACCOUNT_TO_CLOSE)?;
        self.follow_exit(row.id, sent_ms, Some(request));
        self.push(HostToPluginMsg::Flatten {
            account,
            request,
            symbol,
        });
        Ok(())
    }

    fn send_close(&mut self, close: &Close) -> Result<(), &'static str> {
        let (_, sent_ms) = self.exit_place()?;
        let (side, quantity) = self.close_size(close)?;
        let intent = OrderIntent::market(side, quantity);
        let order = self.place(intent, wire::OrderRole::Close);
        let order = order.map_err(|_| CLOSE_NOT_SENT)?;
        self.follow_exit(order.id, sent_ms, None);
        self.cancel_triggered();
        Ok(())
    }

    /// The side and the size `close` would leave with now, or why it would not: never
    /// more than is open, nor what another close may still take.
    pub(super) fn close_size(&self, close: &Close) -> Result<(Side, Decimal), &'static str> {
        if !self.is_position_read() {
            return Err(CLOSE_UNKNOWN);
        }
        let Some((side, open)) = self.closable() else {
            return Err(if self.inferred {
                CLOSE_INFERRED_FLAT
            } else {
                CLOSE_FLAT
            });
        };
        if close.of == Some(side) {
            return Err(CLOSE_TURNED);
        }
        if open.is_zero() {
            return Err(CLOSE_SETTLING);
        }
        if self.a_flatten_covers(&close.beside) {
            return Err(CLOSE_COVERED);
        }
        let free = open.saturating_sub(self.covered(side, &close.beside));
        if free <= Decimal::ZERO {
            return Err(CLOSE_COVERED);
        }
        let size = close.most.map_or(free, |most| most.min(free));
        if size <= Decimal::ZERO {
            return Err(CLOSE_NOT_SENT);
        }
        Ok((side, size))
    }

    /// Whether the position was read since the link was last lost.
    pub(super) fn is_position_read(&self) -> bool {
        self.baselined && !self.unknown && self.link == LinkState::Up
    }

    /// An exit leaves: what was not carried out there before is over.
    pub(super) fn follow_exit(&mut self, id: OrderId, sent_ms: i64, request: Option<u64>) {
        let Some(one) = self.orders.get_mut(&id) else {
            return;
        };
        one.exits = request.is_none();
        let at = one.place();
        self.end_unsent(|line| line.is_of(&at));
        self.exits.push(SentExit {
            id,
            sent_ms,
            request,
            answered: request.is_none(),
            over_at: None,
            finished: false,
        });
    }

    // --- followed ---------------------------------------------------------

    /// Those sent to `symbol` on the account named, and not finished.
    pub(super) fn exits_at(&self, symbol: &str) -> impl Iterator<Item = &SentExit> {
        self.exits.iter().filter(move |exit| {
            let row = self.orders.get(&exit.id);
            !exit.finished && row.is_some_and(|row| self.is_at(row, symbol))
        })
    }

    pub(super) fn exits_here(&self) -> impl Iterator<Item = &SentExit> {
        (self.symbol().into_iter()).flat_map(move |symbol| self.exits_at(symbol))
    }

    fn must_wait(&self) -> bool {
        let latest = self.exits_here().map(|exit| exit.sent_ms).max();
        (latest.zip(self.clock)).is_some_and(|(sent, now)| !waited(sent, now))
    }

    /// Whether one here only lacks the position read after it.
    pub(super) fn wants_position(&self) -> bool {
        self.exits_here().any(|exit| exit.over_at.is_some())
    }

    /// Whether a flatten here that `beside` does not name may still close all that is
    /// open, however little was when it was pressed.
    fn a_flatten_covers(&self, beside: &[String]) -> bool {
        let live = |exit: &SentExit| {
            let row = self.orders.get(&exit.id);
            row.is_some_and(|row| row.stage().is_shown() && !beside.contains(row.tag()))
        };
        (self.exits_here())
            .any(|exit| exit.request.is_some() && exit.over_at.is_none() && live(exit))
    }

    /// Whether a flatten here is neither finished nor in doubt yet.
    pub(super) fn flatten_runs(&self) -> bool {
        (self.exits_here()).any(|exit| exit.request.is_some() && self.is_on_its_way(exit))
    }

    /// Whether a flatten here is not finished: it cancels the set itself.
    pub(super) fn a_flatten_is_open(&self) -> bool {
        self.exits_here().any(|exit| exit.request.is_some())
    }

    fn is_on_its_way(&self, exit: &SentExit) -> bool {
        let stage = self.orders.get(&exit.id).map(Tracked::stage);
        matches!(stage, Some(Stage::OnItsWay { .. }))
    }

    pub(super) fn awaits_answer(&self, exit: &SentExit) -> bool {
        !exit.answered && self.is_on_its_way(exit)
    }

    /// Whether an exit sent to `symbol` has a result nobody read: here until a snapshot
    /// said the position after it, elsewhere while it may still trade.
    pub(super) fn is_exit_unread(&self, symbol: &str) -> bool {
        let here = self.symbol() == Some(symbol);
        let checked = |exit: &SentExit| {
            let stage = self.orders.get(&exit.id).map(Tracked::stage);
            stage == Some(Stage::Acknowledged)
        };
        (self.exits_at(symbol)).any(|exit| exit.over_at.is_none() || (here && !checked(exit)))
    }

    /// Whether `tag` is a closing order of a flatten followed here, and then whether
    /// the position was taken since that was sent, so that it may include its fills.
    pub(super) fn closes_for_a_flatten(&self, tag: &str) -> Option<bool> {
        let of = |exit: &&SentExit| exit.request.is_some_and(|request| closes_for(tag, request));
        let row = self.orders.get(&self.exits.iter().find(of)?.id)?;
        row.is_on(self.named.as_ref()).then_some(row.maybe_counted)
    }

    /// Whether another flatten was sent where `row` was, after `request`: what is said
    /// of that one goes for both.
    fn is_replaced(&self, request: u64, row: &Tracked) -> bool {
        self.exits.iter().any(|later| {
            let there = self.orders.get(&later.id);
            later.request > Some(request) && there.is_some_and(|there| there.place() == row.place())
        })
    }

    /// The answer to a flatten. A second one says nothing new.
    pub(super) fn on_flatten_result(
        &mut self,
        request: u64,
        sent: bool,
        rows: &[OrderReport],
        (reason, text): (Option<RefusalReason>, Option<&str>),
        events: &mut Vec<VenueEvent>,
    ) {
        let asked = |exit: &&mut SentExit| exit.request == Some(request) && !exit.answered;
        let Some(exit) = self.exits.iter_mut().find(asked) else {
            return;
        };
        exit.answered = true;
        let Some(row) = self.orders.get(&exit.id) else {
            return;
        };
        let (at, replaced) = (row.place(), self.is_replaced(request, row));
        if self.named == at.0 {
            for row in rows {
                self.note_order(row);
                if let Some(tag) = tag_of(row) {
                    self.on_order(tag, row, events);
                }
            }
        }
        let its_own = |row: &OrderReport| {
            let tag = row.id.as_deref();
            tag.is_some_and(|tag| closes_for(tag, request))
        };
        let live = |row: &&OrderReport| {
            !row.status.is_final() && !(its_own(row) && row.status != OrderStatus::Unknown)
        };
        let left: Vec<String> = rows.iter().filter(live).map(name_left).collect();
        let named = !left.is_empty();
        let left = format!("; still at the broker: {}", left.join(", "));
        let left = if named { left.as_str() } else { "" };
        let earlier = |row: &OrderReport| {
            row.role == Some(wire::OrderRole::Close) && !row.status.is_final() && !its_own(row)
        };
        let nothing_new = if sent { !named } else { replaced };
        if nothing_new {
            return;
        }
        let said = if sent {
            format!("the flatten left orders{left}")
        } else if reason.is_none() && rows.iter().any(earlier) {
            format!("{FLATTEN_COVERED}{left}")
        } else {
            format!("{MAY_BE_OPEN}: {}{left}", said_why(reason, text))
        };
        if !sent {
            events.push(refusal(reason, text, VenueRequest::Close));
        }
        self.keep(at, said, true, named);
    }

    /// Which exits are over, by all that is known now. One that was finished is followed
    /// again when an order of it turns out to be live.
    pub(super) fn note_over(&mut self) {
        for exit in &mut self.exits {
            let Some(row) = self.orders.get(&exit.id) else {
                continue;
            };
            let settled = !row.stage().is_shown();
            let over = match exit.request {
                None => settled,
                Some(request) => {
                    let mut closes = self.orders.values().filter(|one| one.closes_for(request));
                    (exit.answered || settled) && closes.all(|one| !one.stage().is_shown())
                }
            };
            if exit.finished && over {
                continue;
            }
            exit.finished = false;
            // An acknowledgement shortens no wait, and what it was given for may turn
            // out to be live after all.
            let checked = row.stage() == Stage::Acknowledged;
            let early = checked && self.clock.is_some_and(|now| !waited(exit.sent_ms, now));
            let since = exit.over_at.unwrap_or(self.last_request);
            exit.over_at = (over && !early).then_some(since);
        }
    }

    /// After everything heard and every tick: whether the exit that waits goes now.
    pub(super) fn run_exits(&mut self, events: &mut Vec<VenueEvent>) {
        self.note_over();
        let waits_for_a_size = |waiting: &Waiting| waiting.exit != Exit::Flatten && self.unknown;
        if self.waiting.as_ref().is_some_and(waits_for_a_size) {
            self.drop_waiting(events);
        }
        if !self.must_wait()
            && let Some(waiting) = self.waiting.take()
        {
            self.send_exit(&waiting.exit, events);
        }
        if !self.unsent.is_empty() && self.position_proven() && self.is_flat() {
            let here = self.place_shown();
            self.end_unsent(|line| line.is_of(&here) && !line.left);
        }
    }

    /// The broker stated `net` at `symbol` in the snapshot `request`.
    pub(super) fn finish_exits(
        &mut self,
        symbol: &str,
        request: u64,
        net: Decimal,
        events: &mut Vec<VenueEvent>,
    ) {
        let over = |exit: &&SentExit| exit.over_at.is_some_and(|over| request > over);
        let done = self.exits_at(symbol).filter(over).map(|exit| exit.id);
        for id in done.collect::<Vec<_>>() {
            let mut all = self.exits.iter_mut();
            let (Some(exit), Some(row)) = (all.find(|exit| exit.id == id), self.orders.get(&id))
            else {
                continue;
            };
            exit.finished = true;
            let Some(flatten) = exit.request else {
                continue;
            };
            let checked = row.stage() == Stage::Acknowledged || self.is_replaced(flatten, row);
            if !net.is_zero() && !checked {
                let at = row.place();
                let shows = format!("the broker still shows {net} after the flatten");
                self.keep(at, format!("{MAY_BE_OPEN}: {shows}"), true, false);
                events.push(VenueEvent::Notice(VenueNotice::CloseWhileChanging));
            }
            self.move_to(id, Stage::Ended, events);
        }
    }

    /// The place, the session or the position it was pressed for is gone.
    pub(super) fn drop_waiting(&mut self, events: &mut Vec<VenueEvent>) {
        if self.waiting.take().is_some() {
            let said = VenueNotice::ExitDropped.to_string();
            self.keep(self.place_shown(), said, false, false);
            events.push(VenueEvent::Notice(VenueNotice::ExitDropped));
        }
    }

    /// Whether an exit waits for the one before it.
    #[must_use]
    pub fn exit_waits(&self) -> bool {
        self.waiting.is_some()
    }

    /// Whether an exit has yet to leave, or a close or the closing half of a reverse to
    /// be answered. A flatten's answer the link hears itself.
    #[must_use]
    pub fn needs_session(&self) -> bool {
        let unanswered = |exit: &SentExit| {
            let stage = self.orders.get(&exit.id).map(Tracked::stage);
            exit.request.is_none() && matches!(stage, Some(Stage::OnItsWay { .. } | Stage::Queued))
        };
        self.exit_waits() || self.owes_a_flatten() || self.exits.iter().any(unanswered)
    }

    // --- not carried out --------------------------------------------------

    /// A close, or a reverse, that ended before all of it was filled.
    pub(super) fn say_cut_short(&mut self, id: OrderId, report: &OrderReport) {
        let (filled, size) = (report.filled, report.quantity);
        let Some(one) = self.orders.get(&id).filter(|one| one.exits) else {
            return;
        };
        if filled < size {
            let said = if filled.is_zero() {
                "NOTHING WAS CLOSED: the closing order ended".to_owned()
            } else {
                format!("ONLY {filled} OF {size} WAS FILLED: the closing order ended")
            };
            let at = one.place();
            self.keep(at, said, false, false);
        }
    }

    /// The account named and the contract shown, or the chart's symbol without one.
    pub(super) fn place_shown(&self) -> Place {
        let symbol = self.symbol().unwrap_or(&self.chart);
        (self.named.clone(), symbol.to_owned())
    }

    /// One line per place, which says all that was not carried out there.
    pub(super) fn keep(&mut self, at: Place, said: String, cancels: bool, left: bool) {
        self.revision = self.revision.saturating_add(1);
        let Some(line) = self.unsent.iter_mut().find(|line| line.at == at) else {
            self.unsent.push(Unsent {
                at,
                said,
                cancels,
                left,
            });
            return;
        };
        if !line.said.contains(&said) {
            line.said = format!("{}; {said}", line.said);
        }
        line.cancels |= cancels;
        line.left |= left;
    }

    pub(super) fn end_unsent(&mut self, over: impl Fn(&Unsent) -> bool) {
        let before = self.unsent.len();
        self.unsent.retain(|line| !over(line));
        if self.unsent.len() < before {
            self.revision = self.revision.saturating_add(1);
        }
    }

    /// The closes with no answer once no session is left to give one: a flatten
    /// has its line from the start, a close only its doubt.
    fn unanswered_closes(&self) -> impl Iterator<Item = (OrderId, &Tracked)> {
        let gone = self.session.is_none();
        let closes = (self.exits.iter()).filter(move |exit| gone && exit.request.is_none());
        let rows = closes.filter_map(|exit| Some((exit.id, self.orders.get(&exit.id)?)));
        rows.filter(|(_, row)| row.stage() == Stage::InDoubt)
    }

    /// The session is gone: the list moved if it left a close unclear.
    pub(super) fn note_unanswered_closes(&mut self) {
        let moved = u64::from(self.unanswered_closes().next().is_some());
        self.revision = self.revision.saturating_add(moved);
    }

    /// The trader read of them.
    pub(super) fn check_unanswered_closes(&mut self) {
        let read: Vec<OrderId> = self.unanswered_closes().map(|(id, _)| id).collect();
        for id in read {
            self.move_to(id, Stage::Acknowledged, &mut Vec::new());
        }
    }

    fn unanswered_lines(&self) -> impl Iterator<Item = Mismatch> {
        self.unanswered_closes().map(|(_, row)| {
            let (account, symbol) = row.place();
            Mismatch {
                symbol,
                ticket: None,
                kind: MismatchKind::ExitUnsent {
                    account: account.map(|account| account.login),
                    said: CLOSE_LOST.to_owned(),
                    cancels: false,
                },
            }
        })
    }

    pub(super) fn unsent_exits(&self) -> impl Iterator<Item = Mismatch> {
        let kept = self.unsent.iter().map(|line| Mismatch {
            symbol: line.at.1.clone(),
            ticket: None,
            kind: MismatchKind::ExitUnsent {
                account: line.at.0.as_ref().map(|account| account.login),
                said: line.said.clone(),
                cancels: line.cancels,
            },
        });
        kept.chain(self.unanswered_lines())
    }
}

pub(super) fn goes(event: &VenueEvent) -> bool {
    !matches!(event, VenueEvent::Rejected(_))
}

/// Whether the id `tag` is one of those the closing orders of `request` have.
pub(super) fn closes_for(tag: &str, request: u64) -> bool {
    let rest = tag.strip_prefix(&format!("{}{request}", wire::FLATTEN_ID_PREFIX));
    rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
}

fn name_left(row: &OrderReport) -> String {
    let reference = row.venue_ref.as_deref();
    let name = (row.id.as_deref().or(reference)).unwrap_or("one without a number");
    match row.status {
        OrderStatus::Unknown => format!("{name} (unknown, may still execute)"),
        _ => name.to_owned(),
    }
}
