//! The rule for one order, whole.
//!
//! An order leaves once, from [`PluginCore::place`], under an id drawn for that
//! call. From then on it is in one [`Stage`]:
//!
//! ```text
//! OnItsWay ---- 6 s, or the session or the login ends ----+
//! Queued ------ the session or the login ends ------------+--> InDoubt --> Acknowledged
//! Queued, Working -- absent from a later full snapshot ---+    (the trader checked it)
//! any of them, reported "unknown" ------------------------+
//!
//! any, reported "queued" / "working" --> Queued / Working
//! any, reported filled, cancelled, rejected, expired --> Ended
//! ```
//!
//! `InDoubt` blocks entries on its symbol and account, and nothing else does.
//! Only a report that names the order, on the account it was sent on, or the
//! trader takes it out of there: never time, a new session, or a snapshot that
//! does not list it. `Acknowledged` and `Ended` ignore a further "unknown".
//!
//! Its message names the account, so the plugin sends it there or nowhere. After
//! the account changed, one report about it still counts: refused for that reason.
//! An order of an earlier run is different: it is on the account whose snapshot lists it.
//!
//! Three kinds of order come here: those of this run, those an earlier run sent
//! (`own: true` under another id), and the closing orders of a flatten
//! (`flatten-<request>`, role close). Any other is foreign: counted, never
//! touched, and it blocks nothing. The request of a flatten has a row too, as
//! `flatten <request>`: no report names that, and `exit` says when it ends.

use quantick_engine::Side;
use quantick_plugin_protocol::{
    self as wire, AccountName, FLATTEN_ID_PREFIX, HostToPluginMsg, OrderPlace, OrderReport,
    OrderStatus, RefusalReason,
};
use quantick_trading::reconcile::{Mismatch, MismatchKind, ReconcileReport};
use quantick_trading::{
    Bracket, CancelReason, EntryKind, ExitReason, FillRole, Order, OrderId, OrderIntent, OrderRole,
    RejectReason, VenueEvent, VenueNotice, VenueRequest,
};
use rust_decimal::Decimal;

use super::amend::Change;
use super::exit::{FLATTEN_LOST, FLATTEN_RUNS, closes_for};
use super::{
    CANCEL_NOT_SENT, LINK_DOWN, NO_ACCOUNT, NO_BRACKET, NO_CONDITION, NO_STOP_ENTRY, NOT_VALID,
    PluginCore, refusal, waited,
};

/// Places a price derived from two averages is rounded to.
const PRICE_PLACES: u32 = 8;

/// How the row of a flatten is named, before its number.
pub(super) const FLATTEN_ROW: &str = "flatten ";

/// The account and the contract an order was sent to.
pub(super) type Place = (Option<AccountName>, String);

/// What is known of an order. See the module doc.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Stage {
    /// Sent at this time and not answered yet. Blocks nothing.
    OnItsWay { sent_ms: i64 },
    /// The plugin has it, and the broker may not.
    Queued,
    /// The broker holds it.
    Working,
    /// It may be live, and nobody knows. The reconcile report lists it.
    InDoubt,
    /// The same, and the trader checked it himself.
    Acknowledged,
    /// It can trade no more.
    Ended,
}

impl Stage {
    /// The stage a report of `status` leads to.
    fn after(self, status: OrderStatus) -> Self {
        match status {
            OrderStatus::Queued => Self::Queued,
            OrderStatus::Working | OrderStatus::PartiallyFilled => Self::Working,
            OrderStatus::Unknown => match self {
                Self::Acknowledged | Self::Ended => self,
                _ => Self::InDoubt,
            },
            OrderStatus::Filled
            | OrderStatus::Cancelled
            | OrderStatus::Rejected
            | OrderStatus::Expired => Self::Ended,
        }
    }

    /// Whether the broker may hold it with nobody but this side knowing.
    fn is_unanswered(self) -> bool {
        matches!(self, Self::OnItsWay { .. } | Self::Queued)
    }

    /// Whether it may still trade, as far as the trader is shown.
    pub(super) fn is_shown(self) -> bool {
        !matches!(self, Self::Acknowledged | Self::Ended)
    }
}

/// One order, kept after it ends so that a late report still finds it.
#[derive(Debug, Clone)]
pub(super) struct Tracked {
    /// Its id on the wire.
    tag: String,
    /// The contract it was sent to.
    pub(super) symbol: String,
    /// As sent: the quantity is the whole of it.
    order: Order,
    role: wire::OrderRole,
    /// A core sent it, so it may be cancelled: not so for a flatten's close.
    own: bool,
    /// An earlier run sent it, so its account is only the one it was heard on.
    adopted: bool,
    /// The account it was sent on.
    account: AccountName,
    /// It left as an exit of its own: a close, or a reverse.
    pub(super) exits: bool,
    stage: Stage,
    /// Cumulative: it never falls.
    filled: Decimal,
    /// The most the plugin said, booked here or not.
    said_filled: Decimal,
    /// `filled` times its average price, while the plugin gave one.
    paid: Option<Decimal>,
    venue_ref: Option<u64>,
    /// A cancel was sent from here.
    pub(super) cancelled: bool,
    /// That of a protective order was refused or never answered.
    pub(super) cancel_failed: bool,
    /// A cancel of it was never answered, and no snapshot asked for above this
    /// number has listed it as working since: it may be gone.
    pub(super) cancel_unanswered: Option<u64>,
    /// The position was taken as the plugin said it since this was known, so it may
    /// include a fill that is reported later.
    pub(super) maybe_counted: bool,
    /// Its bracket was taken as what is wanted of the position.
    pub(super) armed: bool,
    /// A protective stop that became an order at the venue.
    pub(super) triggered: bool,
    /// Its new price, sent and not settled.
    pub(super) change: Option<Change>,
    /// A snapshot asked for above this number was asked for after it was sent.
    asked_before: u64,
}

impl Tracked {
    pub(super) fn left(&self) -> Order {
        let left = self.order.quantity.saturating_sub(self.filled);
        Order {
            quantity: left.max(Decimal::ZERO),
            ..self.order.clone()
        }
    }

    /// Whether `report` is about this order, and not only under its id.
    fn is_as_said(&self, report: &OrderReport) -> bool {
        self.symbol == report.symbol && self.order.side == engine_side(report.side)
    }

    /// The line the trader reads while it is in doubt.
    fn doubt(&self) -> Mismatch {
        Mismatch {
            symbol: self.symbol.clone(),
            ticket: self.venue_ref,
            kind: MismatchKind::OrderInDoubt {
                tag: self.tag.clone(),
                side: self.order.side,
                volume: self.order.quantity,
                price: self.order.price,
            },
        }
    }

    fn request(&self) -> VenueRequest {
        match self.role {
            wire::OrderRole::Close => VenueRequest::Close,
            wire::OrderRole::Stop | wire::OrderRole::Target => VenueRequest::Stops,
            wire::OrderRole::Entry => VenueRequest::Submit,
        }
    }

    /// Whether it trades or ends by itself: a market order, or a close.
    fn is_at_market(&self) -> bool {
        self.order.kind == EntryKind::Market || self.role == wire::OrderRole::Close
    }

    /// Whether it is an order of a protective set.
    pub(super) fn is_protective(&self) -> bool {
        self.is_stop() || self.role == wire::OrderRole::Target
    }

    /// Whether it is the stop of a protective set.
    pub(super) fn is_stop(&self) -> bool {
        self.role == wire::OrderRole::Stop
    }

    /// Whether it is an entry that may still fill at the market, or one in doubt.
    pub(super) fn is_unsettled_entry(&self) -> bool {
        let at_market = self.order.kind == EntryKind::Market && !self.left().quantity.is_zero();
        self.role == wire::OrderRole::Entry && (self.stage == Stage::InDoubt || at_market)
    }

    /// Whether it is an entry at the market, or a resting one that began to fill.
    pub(super) fn is_filling_entry(&self) -> bool {
        self.role == wire::OrderRole::Entry && (self.is_at_market() || !self.filled.is_zero())
    }

    /// Whether it is an entry of ours that rests at its limit.
    pub(super) fn is_resting_limit(&self) -> bool {
        self.own && self.role == wire::OrderRole::Entry && self.order.kind == EntryKind::Limit
    }

    pub(super) fn id(&self) -> OrderId {
        self.order.id
    }

    pub(super) fn price(&self) -> Option<Decimal> {
        self.order.price
    }

    pub(super) fn bracket(&self) -> Bracket {
        self.order.bracket
    }

    pub(super) fn place(&self) -> Place {
        (Some(self.account.clone()), self.symbol.clone())
    }

    pub(super) fn is_on(&self, account: Option<&AccountName>) -> bool {
        account == Some(&self.account)
    }

    /// Whether it is a closing order of the flatten `request`.
    pub(super) fn closes_for(&self, request: u64) -> bool {
        self.role == wire::OrderRole::Close && closes_for(&self.tag, request)
    }

    /// Whether it is the row of a flatten itself, and not one of its orders.
    fn is_a_flatten(&self) -> bool {
        self.tag.starts_with(FLATTEN_ROW)
    }

    pub(super) fn said_filled(&self) -> Decimal {
        self.said_filled
    }

    pub(super) fn tag(&self) -> &String {
        &self.tag
    }

    pub(super) fn stage(&self) -> Stage {
        self.stage
    }

    pub(super) fn side(&self) -> Side {
        self.order.side
    }

    pub(super) fn fill_role(&self) -> (FillRole, ExitReason) {
        match self.role {
            wire::OrderRole::Close => (FillRole::Close, ExitReason::Manual),
            wire::OrderRole::Stop => (FillRole::StopLoss, ExitReason::StopLoss),
            wire::OrderRole::Target => (FillRole::TakeProfit, ExitReason::TakeProfit),
            wire::OrderRole::Entry => (FillRole::Entry(self.order.id), ExitReason::Reversal),
        }
    }
}

impl PluginCore {
    /// Send an entry. A market order against the open position closes too: while an
    /// exit here is not finished, only that half goes, and it waits its turn.
    pub fn submit(&mut self, mut intent: OrderIntent) -> Vec<VenueEvent> {
        intent.price = intent.price.map(|price| self.nearest_step(price));
        intent.bracket = self.on_step(intent.side, intent.bracket);
        if self.halted() {
            return vec![VenueEvent::Rejected(RejectReason::KillHalted)];
        }
        if let Some(sentence) = self.entry_block().or_else(|| not_carried(&intent)) {
            return Self::blocked(sentence);
        }
        if let Some(reason) = self.bracket_block(intent.side, &intent.bracket) {
            return vec![VenueEvent::Rejected(reason)];
        }
        let half = self.closing_half(&intent);
        if let Some(half) = half
            && self.exits_here().next().is_some()
        {
            return self.cut_reverse(&intent, half);
        }
        let order = match self.place(intent, wire::OrderRole::Entry) {
            Ok(order) => order,
            Err(sentence) => return Self::blocked(sentence),
        };
        if let (Some(_), Some(sent_ms)) = (half, self.clock) {
            self.follow_exit(order.id, sent_ms, None);
        }
        self.refresh_views();
        let mut events = vec![VenueEvent::Placed(order)];
        if half.is_some() && self.position_inferred() {
            events.push(VenueEvent::Notice(VenueNotice::CloseWhileChanging));
        }
        events
    }

    /// Send one new order. The only place a message that creates one is built:
    /// its id is drawn here and never again, so no order leaves twice.
    pub(super) fn place(
        &mut self,
        intent: OrderIntent,
        role: wire::OrderRole,
    ) -> Result<Order, &'static str> {
        let (Some(session), Some(account), Some(symbol), Some(sent_ms)) =
            (&self.session, &self.named, self.symbol(), self.clock)
        else {
            return Err(LINK_DOWN);
        };
        let message = OrderPlace {
            account: account.clone(),
            id: format!("{}-{}", self.config.run, self.next_order),
            symbol: symbol.to_owned(),
            side: wire_side(intent.side),
            kind: match intent.kind {
                EntryKind::Market => wire::OrderKind::Market,
                EntryKind::Limit => wire::OrderKind::Limit,
                EntryKind::Stop => wire::OrderKind::Stop,
            },
            role,
            quantity: intent.quantity,
            price: intent.price,
            stop_price: None,
            stop_limit: None,
        };
        if message.validate(&session.execution).is_err() {
            return Err(NOT_VALID);
        }
        let (tag, symbol) = (message.id.clone(), message.symbol.clone());
        let stage = Stage::OnItsWay { sent_ms };
        let order = (self.track(tag, symbol, intent, role, true, stage)).ok_or(LINK_DOWN)?;
        self.push(HostToPluginMsg::OrderPlace(message));
        Ok(order)
    }

    /// Keep an order under the next number. `None` while the account is not known:
    /// nobody could say later where it is.
    pub(super) fn track(
        &mut self,
        tag: String,
        symbol: String,
        intent: OrderIntent,
        role: wire::OrderRole,
        own: bool,
        stage: Stage,
    ) -> Option<Order> {
        let account = self.named.clone()?;
        self.open_on.entry(symbol.clone()).or_insert(Decimal::ZERO);
        let id = OrderId(self.next_order);
        self.next_order = self.next_order.saturating_add(1);
        let order = Order {
            id,
            side: intent.side,
            kind: intent.kind,
            price: intent.price,
            quantity: intent.quantity,
            bracket: intent.bracket,
            cancel_at: None,
            flat_only: false,
            placed_ms: self.mark_timestamp_ms().unwrap_or_default(),
            role: match role {
                wire::OrderRole::Stop => OrderRole::StopLoss,
                wire::OrderRole::Target => OrderRole::TakeProfit,
                wire::OrderRole::Entry | wire::OrderRole::Close => OrderRole::Entry,
            },
            oco: None,
            reduce_only: false,
            origin: None,
        };
        let one = Tracked {
            adopted: false,
            account,
            exits: false,
            tag,
            symbol,
            order: order.clone(),
            role,
            own,
            stage,
            filled: Decimal::ZERO,
            said_filled: Decimal::ZERO,
            paid: Some(Decimal::ZERO),
            venue_ref: None,
            cancelled: false,
            cancel_failed: false,
            cancel_unanswered: None,
            maybe_counted: false,
            armed: false,
            triggered: false,
            change: None,
            asked_before: self.last_request,
        };
        self.orders.insert(id, one);
        Some(order)
    }

    /// Move an order to `next`. The only place a stage changes, so the revision
    /// moves with the list of those in doubt.
    pub(super) fn move_to(&mut self, id: OrderId, next: Stage, events: &mut Vec<VenueEvent>) {
        let Some(one) = self.orders.get_mut(&id) else {
            return;
        };
        let was = std::mem::replace(&mut one.stage, next);
        if was == next {
            return;
        }
        if next == Stage::InDoubt {
            events.push(VenueEvent::Notice(VenueNotice::OutcomeUnknown {
                request: one.request(),
                id: Some(id),
            }));
            let at = one.place();
            if (self.exits.iter()).any(|exit| exit.is_flatten(id)) {
                self.keep(at, FLATTEN_LOST.to_owned(), true, false);
            }
        }
        if was == Stage::InDoubt || next == Stage::InDoubt {
            self.revision = self.revision.saturating_add(1);
        }
    }

    /// What was sent [`super::WAIT_MS`] before `now_ms` and not answered is in
    /// doubt. With no time, because nobody will answer any more, all that is
    /// unanswered.
    pub(super) fn doubt_unanswered(&mut self, now_ms: Option<i64>, events: &mut Vec<VenueEvent>) {
        let over = |one: &Tracked| match (one.stage, now_ms) {
            (Stage::OnItsWay { sent_ms }, Some(now_ms)) => waited(sent_ms, now_ms),
            (stage, None) => stage.is_unanswered(),
            _ => false,
        };
        for id in self.ids(over) {
            self.move_to(id, Stage::InDoubt, events);
        }
    }

    /// An order the plugin had, and leaves out of a complete snapshot asked for
    /// after that, may be anywhere. One still on its way has its 6 s.
    pub(super) fn doubt_absent(
        &mut self,
        request: u64,
        rows: &[OrderReport],
        events: &mut Vec<VenueEvent>,
    ) {
        let listed = |one: &Tracked| rows.iter().any(|row| row.id.as_ref() == Some(&one.tag));
        let absent = self.ids(|one| {
            matches!(one.stage, Stage::Queued | Stage::Working)
                && self.is_here(one)
                && request > one.asked_before
                && !listed(one)
        });
        for id in absent {
            self.move_to(id, Stage::InDoubt, events);
        }
    }

    /// The state of the order `tag`, from a report or a row of a snapshot, on the
    /// account this session named.
    pub(super) fn on_order(
        &mut self,
        tag: &str,
        report: &OrderReport,
        events: &mut Vec<VenueEvent>,
    ) {
        let known = (self.orders.iter()).find(|(_, one)| one.tag == tag);
        let id = match known {
            Some((_, one)) if !one.is_as_said(report) => return,
            Some((id, one)) if Some(&one.account) == self.named.as_ref() => *id,
            Some((id, one)) => {
                // Of an earlier account, and that one's plugin refuses to send it.
                if one.stage != Stage::Ended && was_not_sent(report) {
                    let id = *id;
                    events.push(refused(report, one));
                    self.move_to(id, Stage::Ended, events);
                    self.say_cut_short(id, report);
                }
                return;
            }
            // Not sent from here to this place, and over.
            None if report.status.is_final() && self.closes_for_a_flatten(tag).is_none() => return,
            None => match self.adopt(tag, report) {
                Some(id) => id,
                None => return,
            },
        };
        // A fill on a symbol not shown stays unread: the snapshot there has it.
        let here = self.orders.get(&id).is_some_and(|one| self.is_here(one));
        let Some(one) = self.orders.get_mut(&id) else {
            return;
        };
        if report.filled > one.said_filled {
            let new = report
                .filled
                .saturating_sub(one.said_filled.max(one.filled));
            let entry = one.role == wire::OrderRole::Entry;
            // An exit alone opens nothing to speak of.
            let open = self
                .open_on
                .get(&one.symbol)
                .is_some_and(|net| !net.is_zero());
            if !new.is_zero() && (entry || open || self.unnetted.contains_key(&one.symbol)) {
                let net = self.unnetted.entry(one.symbol.clone()).or_default();
                *net = net.saturating_add(match one.order.side {
                    Side::Buy => new,
                    Side::Sell => -new,
                });
            }
            one.said_filled = report.filled;
            if !here {
                // Who acknowledges what is open there did not read of this fill yet.
                self.revision = self.revision.saturating_add(1);
            }
        }
        let said = (report.filled.saturating_sub(one.filled)).max(Decimal::ZERO);
        let fresh = if here { said } else { Decimal::ZERO };
        let closes = one.exits || one.role == wire::OrderRole::Close;
        if !here && closes && !said.is_zero() {
            self.filled_away.insert(one.symbol.clone());
        }
        let mut price = None;
        if !fresh.is_zero() {
            let paid = paid(report);
            price = price_between(one.paid, paid, fresh);
            one.paid = paid;
            one.filled = report.filled;
        }
        let line = (one.venue_ref, one.order.price);
        let said_ref = (report.venue_ref.as_deref()).and_then(|said| said.parse().ok());
        one.venue_ref = one.venue_ref.or(said_ref);
        let said_price = match one.order.kind {
            EntryKind::Market => None,
            EntryKind::Limit => report.price,
            EntryKind::Stop => report.stop_price,
        };
        one.order.price = said_price.or(one.order.price);
        if one.is_protective() {
            // The venue may shrink one order of a pair as the other fills.
            one.order.quantity = report.quantity;
            one.triggered = report.triggered == Some(true);
        }
        if one.stage == Stage::InDoubt && line != (one.venue_ref, one.order.price) {
            self.revision = self.revision.saturating_add(1);
        }
        let (was, next) = (one.stage, one.stage.after(report.status));
        self.move_to(id, next, events);
        let priced = said_price.is_some() && report.status != OrderStatus::Unknown;
        if priced || next == Stage::Ended {
            self.settle_change(id, events);
        }
        let Some(one) = self.orders.get(&id).cloned() else {
            return;
        };
        if next == Stage::Working
            && was != Stage::Working
            && let Some(venue_ref) = one.venue_ref
        {
            events.push(VenueEvent::Notice(VenueNotice::Acknowledged {
                id,
                venue_ref,
            }));
        }
        if !fresh.is_zero() {
            self.fill(&one, fresh, price, events);
        }
        if !said.is_zero() {
            self.arm(id);
        }
        if one.is_protective() {
            self.hear_set(&one.symbol);
        }
        if next == Stage::Ended && was != Stage::Ended {
            self.say_cut_short(id, report);
            match report.status {
                OrderStatus::Rejected => {
                    events.push(refused(report, &one));
                }
                OrderStatus::Cancelled | OrderStatus::Expired => {
                    let reason = if one.is_protective() && self.book.position().is_none() {
                        CancelReason::PositionClosed
                    } else if one.is_protective() && one.cancelled {
                        CancelReason::BracketReplaced
                    } else if one.cancelled {
                        CancelReason::User
                    } else {
                        CancelReason::Venue
                    };
                    let order = one.left();
                    events.push(VenueEvent::Cancelled { order, reason });
                }
                _ => {}
            }
        }
    }

    /// The position was taken as the plugin said it, whatever was booked here.
    pub(super) fn position_taken(&mut self) {
        for one in self.orders.values_mut() {
            one.maybe_counted = true;
        }
    }

    /// A snapshot is of the account named last, and so is an adopted order that a
    /// row of it says is live. A lone report may be an answer about an earlier one.
    pub(super) fn move_adopted(&mut self, tag: &str, row: &OrderReport) {
        let Some(name) = &self.named else {
            return;
        };
        let away = |one: &&mut Tracked| {
            one.adopted && one.tag == tag && one.is_as_said(row) && one.account != *name
        };
        let Some(one) = self.orders.values_mut().find(away) else {
            return;
        };
        if row.status.is_final() {
            return;
        }
        one.account = name.clone();
        if one.stage == Stage::InDoubt {
            self.revision = self.revision.saturating_add(1);
        }
    }

    /// Whether the order `tag` is followed here.
    pub(super) fn knows(&self, tag: &str) -> bool {
        self.orders.values().any(|one| one.tag == tag)
    }

    /// Whether `row` says that the order `tag` may trade, or that it traded since it was
    /// heard of last. One still unknown after the trader checked it says neither.
    pub(super) fn is_news(&self, tag: &str, row: &OrderReport) -> bool {
        let known = self.orders.values().find(|one| one.tag == tag);
        let next = known
            .map_or(Stage::Queued, Tracked::stage)
            .after(row.status);
        let traded = |one: &Tracked| {
            one.is_on(self.named.as_ref()) && one.is_as_said(row) && row.filled > one.said_filled
        };
        next.is_shown() || known.is_some_and(traded)
    }

    /// The contracts of the orders that may still trade on the account named.
    pub(super) fn live_on(&self) -> impl Iterator<Item = &str> {
        let live = move |one: &&Tracked| one.stage.is_shown() && one.is_on(self.named.as_ref());
        (self.orders.values().filter(live)).map(|one| one.symbol.as_str())
    }

    /// Keep an order heard of before it was known: of an earlier run, whose fills so
    /// far are in the position already, or the close of a flatten sent from here.
    fn adopt(&mut self, tag: &str, report: &OrderReport) -> Option<OrderId> {
        let (kind, price) = match report.kind {
            wire::OrderKind::Market => (EntryKind::Market, None),
            wire::OrderKind::Limit => (EntryKind::Limit, report.price),
            wire::OrderKind::Stop => (EntryKind::Stop, report.stop_price),
        };
        let intent = OrderIntent {
            kind,
            price,
            ..OrderIntent::market(engine_side(report.side), report.quantity)
        };
        let role = report.role.unwrap_or(wire::OrderRole::Entry);
        let (tag, symbol) = (tag.to_owned(), report.symbol.clone());
        let of_a_flatten = self.closes_for_a_flatten(&tag);
        let order = self.track(tag, symbol, intent, role, report.own, Stage::Queued)?;
        let one = self.orders.get_mut(&order.id)?;
        if let Some(maybe_counted) = of_a_flatten {
            one.maybe_counted = maybe_counted;
            return Some(order.id);
        }
        one.adopted = true;
        one.filled = report.filled;
        one.paid = paid(report);
        one.maybe_counted = true;
        Some(order.id)
    }

    // --- cancels ----------------------------------------------------------

    /// Cancel an order sent from here, whatever is known of it and whatever the
    /// gates say. Its own report says when it is gone.
    pub fn cancel(&mut self, id: OrderId) -> Vec<VenueEvent> {
        let (Some(session), Some(sent_ms)) = (&self.session, self.clock) else {
            return Self::blocked(LINK_DOWN);
        };
        if session.account_refused {
            return Self::blocked(NO_ACCOUNT);
        }
        // A session told to end takes nothing more, so a cancel would be lost.
        if self.link_ends {
            return Self::blocked(CANCEL_NOT_SENT);
        }
        let one = (self.orders.get_mut(&id)).filter(|one| one.own && one.stage != Stage::Ended);
        let Some(one) = one else {
            return vec![VenueEvent::Rejected(RejectReason::UnknownOrder(id))];
        };
        (one.cancelled, one.cancel_failed) = (true, false);
        let (account, tag) = (one.account.clone(), one.tag.clone());
        let request = self.take_request(sent_ms);
        self.cancels.insert(request, (id, sent_ms));
        self.push(HostToPluginMsg::OrderCancel {
            account,
            request,
            id: tag,
        });
        Vec::new()
    }

    /// The answer to a cancel, `refused` or done. The order's own report still
    /// follows then.
    pub(super) fn on_result(
        &mut self,
        request: u64,
        refused: Option<VenueEvent>,
        events: &mut Vec<VenueEvent>,
    ) {
        let Some((id, _)) = self.cancels.remove(&request) else {
            return;
        };
        let (Some(refused), Some(one)) = (refused, self.orders.get_mut(&id)) else {
            return;
        };
        // The venue may have ended the other order of a pair by itself.
        if one.is_protective() && one.stage == Stage::Ended {
            return;
        }
        // Nothing asks twice for the end of a set.
        one.cancelled = one.is_protective();
        one.cancel_failed = one.is_protective();
        events.push(refused);
        if one.is_protective() {
            let one = one.clone();
            self.say_cancel_refused(&one, events);
        }
    }

    /// Stop waiting for the cancels sent [`super::WAIT_MS`] before `now_ms`, or
    /// for all. The orders themselves are as known as before.
    pub(super) fn drop_cancels(&mut self, now_ms: Option<i64>, events: &mut Vec<VenueEvent>) {
        let (orders, asked) = (&mut self.orders, self.last_request);
        self.cancels.retain(|_, (id, sent_ms)| {
            let over = now_ms.is_none_or(|now_ms| waited(*sent_ms, now_ms));
            if over {
                events.push(VenueEvent::Notice(VenueNotice::OutcomeUnknown {
                    request: VenueRequest::Cancel,
                    id: Some(*id),
                }));
                if let Some(one) = orders.get_mut(id) {
                    one.cancel_failed = one.is_protective();
                    one.cancel_unanswered = Some(asked);
                }
            }
            !over
        });
    }

    /// A complete list asked for after a cancel timed out still has the order working.
    pub(super) fn keep_a_stop_listed(&mut self, request: u64, tag: &str, row: &OrderReport) {
        let named = self.named.as_ref();
        let listed = |one: &&mut Tracked| one.tag == tag && one.is_on(named) && one.is_as_said(row);
        let working = Stage::Queued.after(row.status) == Stage::Working;
        if let Some(one) = self.orders.values_mut().find(listed)
            && working
            && one.cancel_unanswered.is_some_and(|asked| request > asked)
        {
            one.cancel_unanswered = None;
        }
    }

    // --- doubts -----------------------------------------------------------

    /// Whether an order here may be live with nobody knowing. One that waited too
    /// long counts before the tick that lists it.
    pub(super) fn held_by_an_order(&self, now_ms: i64) -> bool {
        let late = |one: &Tracked| match one.stage {
            Stage::OnItsWay { sent_ms } => waited(sent_ms, now_ms),
            _ => false,
        };
        self.doubts_here().next().is_some()
            || (self.orders.values()).any(|one| late(one) && self.is_here(one))
    }

    pub(super) fn doubts_here(&self) -> impl Iterator<Item = &Tracked> {
        self.shown().filter(|one| one.stage == Stage::InDoubt)
    }

    /// The symbol, and any other account, of an order only this side knows of:
    /// one the trader can acknowledge here first.
    #[must_use]
    pub fn doubt_on(&self) -> Option<String> {
        let doubtful = |one: &&Tracked| one.stage == Stage::InDoubt;
        let all = || self.orders.values();
        let one = (self.doubts_here().next())
            .or_else(|| all().find(doubtful))
            .or_else(|| all().find(|one| one.stage.is_unanswered()))?;
        let (symbol, account) = (&one.symbol, &one.account);
        Some(match &self.named {
            Some(here) if here == account => symbol.clone(),
            Some(here) if (here.login, &here.server) == (account.login, &account.server) => {
                let money = format!("{:?}", account.trade_mode).to_lowercase();
                format!("{symbol} on the {money} account")
            }
            _ => format!("{symbol} on login {}", account.login),
        })
    }

    /// The orders in doubt here and the exits not carried out anywhere; the position
    /// is the broker's own number, so there is nothing else to compare.
    #[must_use]
    pub fn reconcile_report(&self) -> ReconcileReport {
        ReconcileReport {
            mismatches: (self.doubts_here().map(Tracked::doubt))
                .chain(self.unsent_exits())
                .chain(self.unread_by_the_switch())
                .collect(),
            acked: Vec::new(),
            account_unread: self.unknown,
            // With no contract there is nothing to read.
            paused: self.symbol().is_some() && !self.is_read(),
            revision: self.revision,
        }
    }

    /// The trader checked the orders in doubt that `revision` showed. The number stays,
    /// so one press acknowledges the exits it showed too.
    ///
    /// # Errors
    ///
    /// The list moved since, or a flatten is not answered yet: what the trader saw
    /// is about to change then, so he looks again after it.
    pub fn ack_doubts(&mut self, revision: u64) -> Result<(), &'static str> {
        if self.exits_here().any(|exit| self.awaits_answer(exit)) {
            return Err(FLATTEN_RUNS);
        }
        if let Some(sentence) = self.reconcile_report().doubt_ack_block(revision) {
            return Err(sentence);
        }
        let checked = self.ids(|one| one.stage == Stage::InDoubt && self.is_here(one));
        for id in checked {
            self.move_to(id, Stage::Acknowledged, &mut Vec::new());
        }
        self.revision = revision;
        self.refresh_views();
        Ok(())
    }

    /// The trader read of the exits not carried out that `revision` showed, and looked
    /// for himself at the contracts the kill switch could not read. The orders
    /// in doubt are [`Self::ack_doubts`]'s.
    ///
    /// # Errors
    ///
    /// The list moved since, or the position is not read.
    pub fn ack_reconcile(&mut self, revision: u64) -> Result<(), &'static str> {
        if let Some(sentence) = self.reconcile_report().ack_block(revision) {
            return Err(sentence);
        }
        self.end_unsent(|_| true);
        self.check_unanswered_closes();
        self.check_named();
        Ok(())
    }

    // --- views ------------------------------------------------------------

    pub(super) fn ids(&self, wanted: impl Fn(&Tracked) -> bool) -> Vec<OrderId> {
        let found = self.orders.iter().filter(|(_, one)| wanted(one));
        found.map(|(id, _)| *id).collect()
    }

    /// Whether it was sent to the symbol and account shown.
    pub(super) fn is_here(&self, one: &Tracked) -> bool {
        (self.symbol()).is_some_and(|symbol| self.is_at(one, symbol))
    }

    /// Whether it was sent to `symbol` on the account named.
    pub(super) fn is_at(&self, one: &Tracked, symbol: &str) -> bool {
        one.symbol == symbol && one.is_on(self.named.as_ref())
    }

    /// Those here that may still trade.
    pub(super) fn shown(&self) -> impl Iterator<Item = &Tracked> {
        (self.symbol().into_iter()).flat_map(move |symbol| self.shown_at(symbol))
    }

    pub(super) fn shown_at(&self, symbol: &str) -> impl Iterator<Item = &Tracked> {
        (self.orders.values()).filter(move |one| one.stage.is_shown() && self.is_at(one, symbol))
    }

    /// Rebuild what the port lends out: resting orders and market entries, with
    /// what is left of each. A close is in neither: it cannot be cancelled here. Nor is
    /// a protective order: the position has its price.
    pub(super) fn refresh_views(&mut self) {
        let rests = |one: &&Tracked| !one.is_at_market() && !one.is_protective();
        let enters = |one: &&Tracked| {
            one.order.kind == EntryKind::Market && one.role == wire::OrderRole::Entry
        };
        let working = self.shown().filter(rests).map(Tracked::left).collect();
        let entries = self.shown().filter(enters).map(Tracked::left).collect();
        self.working = working;
        self.entries = entries;
    }

    /// Market orders here that may still trade, closes of any kind, and the exit that
    /// waits.
    #[must_use]
    pub fn in_flight(&self) -> usize {
        let sent = self.shown().filter(|one| one.is_at_market()).count();
        sent + usize::from(self.exit_waits())
    }

    /// Closes here that may still trade, each flatten a row beside its own.
    fn closes(&self) -> impl Iterator<Item = &Tracked> {
        self.shown()
            .filter(|one| one.role == wire::OrderRole::Close)
    }

    #[must_use]
    pub fn closes_in_flight(&self) -> usize {
        self.closes().count() + usize::from(self.exit_waits())
    }

    /// The closes in doubt here, by their id.
    #[must_use]
    pub fn unclear_closes(&self) -> Vec<String> {
        let unclear = self.closes().filter(|one| one.stage == Stage::InDoubt);
        unclear.map(|one| one.tag.clone()).collect()
    }

    /// What the closes and the market orders here on `side` that `beside` does not name
    /// may still take, those in doubt too. A flatten is asked about apart:
    /// [`Self::a_flatten_covers`].
    pub(super) fn covered(&self, side: Side, beside: &[String]) -> Decimal {
        let closes = self.shown().filter(|one| {
            one.is_at_market()
                && one.order.side == side
                && !one.is_a_flatten()
                && !beside.contains(&one.tag)
        });
        closes
            .map(|one| one.left().quantity)
            .fold(Decimal::ZERO, Decimal::saturating_add)
    }

    /// What the closes nobody doubts may still take off the open position, and all of
    /// it while an exit waits or a flatten runs.
    #[must_use]
    pub fn closing(&self) -> Decimal {
        let Some(open) = self.book.position() else {
            return Decimal::ZERO;
        };
        if self.exit_waits() || self.flatten_runs() {
            return open.quantity;
        }
        let known = self.closes().filter(|one| {
            one.stage != Stage::InDoubt && one.order.side != open.side && !one.is_a_flatten()
        });
        let left = known
            .map(|one| one.left().quantity)
            .fold(Decimal::ZERO, Decimal::saturating_add);
        left.min(open.quantity)
    }

    /// The broker's own number for an order, when it is one.
    #[must_use]
    pub fn order_ref(&self, id: OrderId) -> Option<u64> {
        self.orders.get(&id)?.venue_ref
    }

    /// Whether the broker holds this order.
    #[must_use]
    pub fn is_acknowledged(&self, id: OrderId) -> bool {
        (self.orders.get(&id)).is_some_and(|one| one.stage == Stage::Working)
    }
}

/// The id an order is followed by: sent by a core, or the close of a flatten.
/// Any other is foreign.
pub(super) fn tag_of(report: &OrderReport) -> Option<&str> {
    let of_flatten =
        |id: &str| id.starts_with(FLATTEN_ID_PREFIX) && report.role == Some(wire::OrderRole::Close);
    let id = report.id.as_deref()?;
    (report.own || of_flatten(id)).then_some(id)
}

/// Whether the plugin refused the order for its account: final, and never live.
pub(super) fn was_not_sent(report: &OrderReport) -> bool {
    report.status == OrderStatus::Rejected && report.reason == Some(RefusalReason::AccountMismatch)
}

fn refused(report: &OrderReport, one: &Tracked) -> VenueEvent {
    refusal(report.reason, report.text.as_deref(), one.request())
}

/// What the venue does not carry yet, if `intent` asks for it.
fn not_carried(intent: &OrderIntent) -> Option<&'static str> {
    if !intent.bracket.is_empty() && intent.kind != EntryKind::Market {
        Some(NO_BRACKET)
    } else if intent.cancel_at.is_some() || intent.flat_only {
        Some(NO_CONDITION)
    } else if intent.kind == EntryKind::Stop {
        Some(NO_STOP_ENTRY)
    } else {
        None
    }
}

pub(super) fn wire_side(side: Side) -> wire::OrderSide {
    match side {
        Side::Buy => wire::OrderSide::Buy,
        Side::Sell => wire::OrderSide::Sell,
    }
}

pub(super) fn engine_side(side: wire::OrderSide) -> Side {
    match side {
        wire::OrderSide::Buy => Side::Buy,
        wire::OrderSide::Sell => Side::Sell,
    }
}

/// What the filled quantity cost; `None` when the plugin gave no average.
fn paid(report: &OrderReport) -> Option<Decimal> {
    if report.filled.is_zero() {
        return Some(Decimal::ZERO);
    }
    report.filled.checked_mul(report.avg_price?)
}

/// The price of the quantity filled between two cumulative costs.
fn price_between(before: Option<Decimal>, now: Option<Decimal>, fresh: Decimal) -> Option<Decimal> {
    let price = now?.checked_sub(before?)?.checked_div(fresh)?;
    (price > Decimal::ZERO).then(|| price.round_dp(PRICE_PLACES).normalize())
}
