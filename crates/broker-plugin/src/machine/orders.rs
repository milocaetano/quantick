//! The rule for one order, whole.
//!
//! An order leaves once, from [`PluginCore::submit`], under an id drawn for that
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
//! touched, and it blocks nothing.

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

use super::{
    LINK_DOWN, NO_ACCOUNT, NO_BRACKET, NO_CONDITION, NO_STOP_ENTRY, NOT_VALID, PluginCore, refusal,
    waited,
};

/// Places a price derived from two averages is rounded to.
const PRICE_PLACES: u32 = 8;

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
    fn is_shown(self) -> bool {
        !matches!(self, Self::Acknowledged | Self::Ended)
    }
}

/// One order, kept after it ends so that a late report still finds it.
#[derive(Debug, Clone)]
pub(super) struct Tracked {
    /// Its id on the wire.
    tag: String,
    /// The contract it was sent to.
    symbol: String,
    /// As sent: the quantity is the whole of it.
    order: Order,
    role: wire::OrderRole,
    /// A core sent it, so it may be cancelled: not so for a flatten's close.
    own: bool,
    /// An earlier run sent it, so its account is only the one it was heard on.
    adopted: bool,
    /// The account it was sent on.
    account: AccountName,
    stage: Stage,
    /// Cumulative: it never falls.
    filled: Decimal,
    /// `filled` times its average price, while the plugin gave one.
    paid: Option<Decimal>,
    venue_ref: Option<u64>,
    /// A cancel was sent from here.
    cancelled: bool,
    /// The position was taken as the plugin said it since this was known, so it may
    /// include a fill that is reported later.
    pub(super) maybe_counted: bool,
    /// A snapshot asked for above this number was asked for after it was sent.
    asked_before: u64,
}

impl Tracked {
    fn left(&self) -> Order {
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
            _ => VenueRequest::Submit,
        }
    }

    /// Whether it trades or ends by itself: a market order, or a close.
    fn is_at_market(&self) -> bool {
        self.order.kind == EntryKind::Market || self.role == wire::OrderRole::Close
    }

    pub(super) fn side(&self) -> Side {
        self.order.side
    }

    pub(super) fn fill_role(&self) -> (FillRole, ExitReason) {
        match self.role {
            wire::OrderRole::Close => (FillRole::Close, ExitReason::Manual),
            _ => (FillRole::Entry(self.order.id), ExitReason::Reversal),
        }
    }
}

impl PluginCore {
    /// Send one new order. The only place a message that creates one is built:
    /// its id is drawn here and never again, so no order leaves twice.
    pub fn submit(&mut self, intent: OrderIntent) -> Vec<VenueEvent> {
        if self.halted {
            return vec![VenueEvent::Rejected(RejectReason::KillHalted)];
        }
        if let Some(sentence) = self.entry_block().or_else(|| not_carried(&intent)) {
            return Self::blocked(sentence);
        }
        let (Some(session), Some(account), Some(symbol), Some(sent_ms)) =
            (&self.session, &self.named, self.symbol(), self.clock)
        else {
            return Self::blocked(LINK_DOWN);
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
            role: wire::OrderRole::Entry,
            quantity: intent.quantity,
            price: intent.price,
            stop_price: None,
            stop_limit: None,
        };
        if message.validate(&session.execution).is_err() {
            return Self::blocked(NOT_VALID);
        }
        let (tag, symbol) = (message.id.clone(), message.symbol.clone());
        let stage = Stage::OnItsWay { sent_ms };
        let Some(order) = self.track(tag, symbol, intent, message.role, true, stage) else {
            return Self::blocked(LINK_DOWN);
        };
        self.push(HostToPluginMsg::OrderPlace(message));
        self.refresh_views();
        vec![VenueEvent::Placed(order)]
    }

    /// Keep an order under the next number. `None` while the account is not known:
    /// nobody could say later where it is.
    fn track(
        &mut self,
        tag: String,
        symbol: String,
        intent: OrderIntent,
        role: wire::OrderRole,
        own: bool,
        stage: Stage,
    ) -> Option<Order> {
        let account = self.named.clone()?;
        self.open_on.insert(symbol.clone());
        let id = OrderId(self.next_order);
        self.next_order = self.next_order.saturating_add(1);
        let order = Order {
            id,
            side: intent.side,
            kind: intent.kind,
            price: intent.price,
            quantity: intent.quantity,
            bracket: Bracket::none(),
            cancel_at: None,
            flat_only: false,
            placed_ms: self.mark_timestamp_ms().unwrap_or_default(),
            role: OrderRole::Entry,
            oco: None,
            reduce_only: false,
            origin: None,
        };
        let one = Tracked {
            adopted: false,
            account,
            tag,
            symbol,
            order: order.clone(),
            role,
            own,
            stage,
            filled: Decimal::ZERO,
            paid: Some(Decimal::ZERO),
            venue_ref: None,
            cancelled: false,
            maybe_counted: false,
            asked_before: self.last_request,
        };
        self.orders.insert(id, one);
        Some(order)
    }

    /// Move an order to `next`. The only place a stage changes, so the revision
    /// moves with the list of those in doubt.
    fn move_to(&mut self, id: OrderId, next: Stage, events: &mut Vec<VenueEvent>) {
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
                }
                return;
            }
            // Not sent from here to this place, and over.
            None if report.status.is_final() => return,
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
        let fresh = if here {
            (report.filled.saturating_sub(one.filled)).max(Decimal::ZERO)
        } else {
            Decimal::ZERO
        };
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
        if one.order.kind == EntryKind::Limit && report.price.is_some() {
            one.order.price = report.price;
        }
        if one.stage == Stage::InDoubt && line != (one.venue_ref, one.order.price) {
            self.revision = self.revision.saturating_add(1);
        }
        let (was, next) = (one.stage, one.stage.after(report.status));
        self.move_to(id, next, events);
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
        if next == Stage::Ended && was != Stage::Ended {
            match report.status {
                OrderStatus::Rejected => {
                    events.push(refused(report, &one));
                }
                OrderStatus::Cancelled | OrderStatus::Expired => {
                    let reason = if one.cancelled {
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

    /// Keep an order this run did not send. What it filled before is in the
    /// position already.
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
        let order = self.track(tag, symbol, intent, role, report.own, Stage::Queued)?;
        let one = self.orders.get_mut(&order.id)?;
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
        let one = (self.orders.get_mut(&id)).filter(|one| one.own && one.stage != Stage::Ended);
        let Some(one) = one else {
            return vec![VenueEvent::Rejected(RejectReason::UnknownOrder(id))];
        };
        one.cancelled = true;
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
        if let Some(refused) = refused {
            if let Some(one) = self.orders.get_mut(&id) {
                one.cancelled = false;
            }
            events.push(refused);
        }
    }

    /// Stop waiting for the cancels sent [`super::WAIT_MS`] before `now_ms`, or
    /// for all. The orders themselves are as known as before.
    pub(super) fn drop_cancels(&mut self, now_ms: Option<i64>, events: &mut Vec<VenueEvent>) {
        self.cancels.retain(|_, (id, sent_ms)| {
            let over = now_ms.is_none_or(|now_ms| waited(*sent_ms, now_ms));
            if over {
                events.push(VenueEvent::Notice(VenueNotice::OutcomeUnknown {
                    request: VenueRequest::Cancel,
                    id: Some(*id),
                }));
            }
            !over
        });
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

    /// The orders in doubt here; the position is the broker's own number, so
    /// there is nothing else to compare.
    #[must_use]
    pub fn reconcile_report(&self) -> ReconcileReport {
        ReconcileReport {
            mismatches: self.doubts_here().map(Tracked::doubt).collect(),
            acked: Vec::new(),
            account_unread: self.unknown,
            paused: !self.is_read(),
            revision: self.revision,
        }
    }

    /// The trader checked the orders in doubt that `revision` showed.
    ///
    /// # Errors
    ///
    /// The list moved since.
    pub fn ack_doubts(&mut self, revision: u64) -> Result<(), &'static str> {
        if let Some(sentence) = self.reconcile_report().doubt_ack_block(revision) {
            return Err(sentence);
        }
        let checked = self.ids(|one| one.stage == Stage::InDoubt && self.is_here(one));
        for id in checked {
            self.move_to(id, Stage::Acknowledged, &mut Vec::new());
        }
        self.refresh_views();
        Ok(())
    }

    /// The report lists orders in doubt only, and those are [`Self::ack_doubts`]'s.
    ///
    /// # Errors
    ///
    /// The list moved since `revision`, or the position is not read.
    pub fn ack_reconcile(&self, revision: u64) -> Result<(), &'static str> {
        self.reconcile_report()
            .ack_block(revision)
            .map_or(Ok(()), Err)
    }

    // --- views ------------------------------------------------------------

    fn ids(&self, wanted: impl Fn(&Tracked) -> bool) -> Vec<OrderId> {
        let found = self.orders.iter().filter(|(_, one)| wanted(one));
        found.map(|(id, _)| *id).collect()
    }

    /// Whether it was sent to the symbol and account shown.
    fn is_here(&self, one: &Tracked) -> bool {
        self.symbol() == Some(one.symbol.as_str()) && self.named.as_ref() == Some(&one.account)
    }

    /// Those here that may still trade.
    pub(super) fn shown(&self) -> impl Iterator<Item = &Tracked> {
        (self.orders.values()).filter(|one| one.stage.is_shown() && self.is_here(one))
    }

    /// Rebuild what the port lends out: resting orders and market entries, with
    /// what is left of each. A close is in neither: it cannot be cancelled here.
    pub(super) fn refresh_views(&mut self) {
        let rests = |one: &&Tracked| !one.is_at_market();
        let enters = |one: &&Tracked| {
            one.order.kind == EntryKind::Market && one.role == wire::OrderRole::Entry
        };
        let working = self.shown().filter(rests).map(Tracked::left).collect();
        let entries = self.shown().filter(enters).map(Tracked::left).collect();
        self.working = working;
        self.entries = entries;
    }

    /// Market orders here that may still trade, and closes of any kind.
    #[must_use]
    pub fn in_flight(&self) -> usize {
        self.shown().filter(|one| one.is_at_market()).count()
    }

    /// Closes here that may still trade: those of a flatten an earlier run sent.
    fn closes(&self) -> impl Iterator<Item = &Tracked> {
        self.shown()
            .filter(|one| one.role == wire::OrderRole::Close)
    }

    #[must_use]
    pub fn closes_in_flight(&self) -> usize {
        self.closes().count()
    }

    /// The closes in doubt here, by their id.
    #[must_use]
    pub fn unclear_closes(&self) -> Vec<String> {
        let unclear = self.closes().filter(|one| one.stage == Stage::InDoubt);
        unclear.map(|one| one.tag.clone()).collect()
    }

    /// What the closes nobody doubts may still take off the open position.
    #[must_use]
    pub fn closing(&self) -> Decimal {
        let Some(open) = self.book.position() else {
            return Decimal::ZERO;
        };
        let known = (self.closes())
            .filter(|one| one.stage != Stage::InDoubt && one.order.side != open.side);
        let left = known.fold(Decimal::ZERO, |sum, one| {
            sum.saturating_add(one.left().quantity)
        });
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
    if !intent.bracket.is_empty() {
        Some(NO_BRACKET)
    } else if intent.cancel_at.is_some() || intent.flat_only {
        Some(NO_CONDITION)
    } else if intent.kind == EntryKind::Stop {
        Some(NO_STOP_ENTRY)
    } else {
        None
    }
}

fn wire_side(side: Side) -> wire::OrderSide {
    match side {
        Side::Buy => wire::OrderSide::Buy,
        Side::Sell => wire::OrderSide::Sell,
    }
}

fn engine_side(side: wire::OrderSide) -> Side {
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
