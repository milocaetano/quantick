//! What the plugin says, folded into the venue: the session, each report, and
//! the snapshots that settle what reports left open.
//!
//! Fills come only from an order's cumulative `filled`, so a repeated report
//! adds nothing. A position the fills do not explain is judged on complete
//! snapshots alone, where orders and position were taken together: a move
//! towards zero is an unattributed close, anything else a mismatch the trader
//! must acknowledge.

use quantick_engine::Side;
use quantick_plugin_protocol::{
    self as wire, OrderReport, OrderStatus, PluginExecution, PluginToHostMsg, PositionReport,
};
use quantick_trading::reconcile::{Expected, Observed, PositionLine, reconcile};
use quantick_trading::{
    AccountFacts, Book, CancelReason, EntryKind, ExitReason, Fill, FillRole, LinkState, MarginMode,
    OrderId, OrderIntent, OrderRole, Position, TradeMode, VenueEvent, VenueNotice, VenueRequest,
};
use rust_decimal::Decimal;

use super::{
    Fate, NOT_NETTING, Persisting, PluginCore, Tracked, reducing_side, refusal, same_sign,
};
use crate::link::ExecEvent;

/// The most characters of a plugin's sentence kept for the status line.
const SENTENCE_CHARS: usize = 200;
/// Places a price derived from two averages is rounded to.
const PRICE_PLACES: u32 = 8;

const FLATTEN_CLOSED: &str = "the flatten; its fill price was not reported, estimated here";
const CLOSED_ELSEWHERE: &str = "not by this application; price estimated here";
const UNPRICED_FILL: &str = "own order; its fill price was not reported, estimated here";
const FLATTEN_LEFT_OPEN: &str =
    "the flatten ended and the position is still open - flatten again if you still want out";

impl PluginCore {
    /// Fold one thing the session observed into the venue.
    pub fn on_event(&mut self, event: ExecEvent) -> Vec<VenueEvent> {
        let mut events = Vec::new();
        match event {
            ExecEvent::Connected(execution) => self.on_connected(execution, &mut events),
            ExecEvent::Disconnected => self.on_disconnected(&mut events),
            ExecEvent::Message(message) if self.execution.is_some() => {
                self.heard = true;
                if std::mem::take(&mut self.stale) {
                    // The session that went silent speaks again.
                    self.watch();
                }
                self.on_message(*message, &mut events);
            }
            ExecEvent::Message(_) => {}
        }
        self.refresh_views();
        events
    }

    // --- the session --------------------------------------------------------

    fn on_connected(&mut self, execution: PluginExecution, events: &mut Vec<VenueEvent>) {
        // A hello with no goodbye before it still ends the session it replaces.
        self.on_disconnected(events);
        self.incompatible = execution.validate().is_err();
        if self.incompatible {
            return;
        }
        self.execution = Some(execution);
        self.heard = true;
        self.watch();
        let flattening: Vec<String> = self.flattens.keys().cloned().collect();
        for symbol in flattening {
            if Some(symbol.as_str()) != self.symbol() {
                self.ask(&symbol);
            }
        }
    }

    fn on_disconnected(&mut self, events: &mut Vec<VenueEvent>) {
        // Nothing said so far binds the next session.
        self.execution = None;
        self.stale = false;
        self.broker_up = None;
        self.broker_sentence = None;
        self.account_fresh = false;
        self.gate = None;
        self.gate_sentence = None;
        self.lose_session(events);
    }

    /// The session ended or went silent: what was not answered may never be,
    /// so each such order is unknown from here.
    pub(super) fn lose_session(&mut self, events: &mut Vec<VenueEvent>) {
        self.snapshots.clear();
        self.asked_ms = None;
        for flatten in self.flattens.values_mut() {
            flatten.judged_from.get_or_insert(self.next_request);
        }
        self.drop_link(events);
        let unanswered: Vec<OrderId> = (self.orders.iter())
            .filter(|(_, own)| matches!(own.fate, Fate::Sent | Fate::Queued))
            .map(|(id, _)| *id)
            .collect();
        for id in unanswered {
            self.mark_unknown(id, events);
        }
        let requests: Vec<u64> = self.requests.keys().copied().collect();
        for number in requests {
            self.abandon_request(number, events);
        }
    }

    /// The broker cannot be reached: what is shown is the last known state.
    fn drop_link(&mut self, events: &mut Vec<VenueEvent>) {
        self.synced = false;
        self.reported = None;
        self.last = None;
        if self.link == LinkState::Up {
            self.link = LinkState::Lost;
            events.push(VenueEvent::Notice(VenueNotice::LinkLost));
        }
    }

    /// Up needs the plugin's own link, the account and a complete snapshot of
    /// the symbol, where the chart has one.
    fn raise_link(&mut self, events: &mut Vec<VenueEvent>) {
        let reached =
            self.reach_block().is_none() && self.broker_up == Some(true) && self.account_fresh;
        if reached && self.halt_owed {
            // An exit: it does not wait for the snapshot.
            self.sweep();
        }
        let ready = reached && (self.synced || self.mapped.is_none());
        if self.link == LinkState::Up || !ready {
            return;
        }
        if self.link == LinkState::Lost {
            events.push(VenueEvent::Notice(VenueNotice::LinkRestored));
        }
        self.link = LinkState::Up;
    }

    pub(super) fn mark_unknown(&mut self, id: OrderId, events: &mut Vec<VenueEvent>) {
        let Some(own) = self.orders.get_mut(&id) else {
            return;
        };
        own.fate = Fate::Unknown;
        self.revision = self.revision.saturating_add(1);
        // A close has no number the trader ever saw.
        let id = (!own.closing).then_some(id);
        let lost = VenueNotice::OutcomeUnknown { id };
        events.push(VenueEvent::Notice(lost));
        self.refresh_views();
    }

    /// Stop waiting for a cancel's or an amend's answer. The order itself is as
    /// known as before, and a snapshot says what became of its price.
    pub(super) fn abandon_request(&mut self, number: u64, events: &mut Vec<VenueEvent>) {
        let Some(request) = self.requests.remove(&number) else {
            return;
        };
        let Some(own) = self.orders.get_mut(&request.id) else {
            return;
        };
        if request.amended_from.is_some() {
            own.amending = false;
        }
        if !own.live() {
            return;
        }
        let symbol = own.symbol.clone();
        let lost = VenueNotice::OutcomeUnknown {
            id: (!own.closing).then_some(request.id),
        };
        events.push(VenueEvent::Notice(lost));
        self.ask(&symbol);
    }

    // --- messages in --------------------------------------------------------

    fn on_message(&mut self, message: PluginToHostMsg, events: &mut Vec<VenueEvent>) {
        match message {
            PluginToHostMsg::ExecAccount {
                login,
                server,
                company,
                trade_mode,
                margin_mode,
                balance,
                currency,
            } => {
                let facts = AccountFacts {
                    login,
                    server,
                    company,
                    trade_mode: self.trade_mode(trade_mode),
                    margin_mode: match margin_mode {
                        wire::MarginMode::Netting => MarginMode::Netting,
                        wire::MarginMode::Exchange => MarginMode::Exchange,
                        wire::MarginMode::Hedging => MarginMode::Hedging,
                        wire::MarginMode::Unknown => MarginMode::Unknown,
                    },
                    balance,
                    currency,
                };
                self.on_account(facts, events);
            }
            PluginToHostMsg::ExecLink { up, sentence } => {
                let was = self.broker_up.replace(up);
                self.broker_sentence = clean(sentence.as_deref());
                if !up {
                    self.drop_link(events);
                } else if was == Some(false) || (!self.synced && self.snapshots.is_empty()) {
                    self.watch();
                }
            }
            PluginToHostMsg::ExecStatus { entries, sentence } => {
                self.gate = Some(entries);
                self.gate_sentence = clean(sentence.as_deref());
            }
            PluginToHostMsg::OrderReport(report) => self.on_order(&report, events),
            PluginToHostMsg::PositionReport(said) => self.on_position(said),
            PluginToHostMsg::RequestResult { request, ok, text } => {
                self.on_result(request, ok, text.as_deref(), events);
            }
            PluginToHostMsg::ExecSnapshot {
                request,
                symbol,
                orders,
                position,
                complete,
            } => {
                if self.snapshots.remove(&request) {
                    if complete && Some(symbol.as_str()) == self.symbol() {
                        self.foreign.clear();
                    }
                    for row in &orders {
                        self.on_order(row, events);
                    }
                    if complete {
                        self.on_complete(request, &symbol, &orders, position, events);
                    }
                }
            }
            PluginToHostMsg::QuoteReference {
                symbol,
                last: Some(last),
                ..
            } if Some(symbol.as_str()) == self.symbol() => self.last = Some(last),
            _ => {}
        }
        self.raise_link(events);
    }

    fn trade_mode(&self, said: wire::TradeMode) -> TradeMode {
        if self.config.treat_as_real {
            return TradeMode::Real;
        }
        match said {
            wire::TradeMode::Demo => TradeMode::Demo,
            wire::TradeMode::Contest => TradeMode::Contest,
            wire::TradeMode::Real => TradeMode::Real,
            wire::TradeMode::Unknown => TradeMode::Unknown,
        }
    }

    fn on_account(&mut self, facts: AccountFacts, events: &mut Vec<VenueEvent>) {
        let known = self.account.as_ref();
        let changed = known.is_some_and(|known| !known.same_account(&facts));
        let was_refused = known.is_some_and(|known| !known.margin_mode.nets());
        if changed {
            // An order of unknown outcome is still the trader's to check; all
            // else belonged to the other account.
            self.orders
                .retain(|_, own| matches!(own.fate, Fate::Unknown | Fate::Dropped));
            let orders = &self.orders;
            self.by_wire.retain(|_, id| orders.contains_key(id));
            self.requests.clear();
            self.flattens.clear();
            // The kill switch was pressed on the other account.
            self.halt_owed = false;
            self.forget_symbol_view();
            self.left_behind.clear();
            events.push(VenueEvent::Notice(VenueNotice::AccountChanged));
            // Answers already on their way describe the other account.
            self.snapshots.clear();
            self.watch();
        }
        if !facts.margin_mode.nets() && (changed || !was_refused) {
            events.push(VenueEvent::Notice(VenueNotice::AccountRefused(NOT_NETTING)));
        }
        self.account = Some(facts);
        self.account_fresh = true;
    }

    fn on_result(
        &mut self,
        request: u64,
        ok: bool,
        text: Option<&str>,
        events: &mut Vec<VenueEvent>,
    ) {
        let judged_from = self.next_request;
        let flattening = (self.flattens.iter_mut()).find(|(_, f)| f.request == request);
        if let Some((symbol, flatten)) = flattening {
            flatten.judged_from = Some(judged_from);
            flatten.refused = !ok;
            let symbol = symbol.clone();
            if !ok {
                events.push(VenueEvent::Rejected(refusal(text, VenueRequest::Close)));
            }
            self.ask(&symbol);
            return;
        }
        let Some(waiting) = self.requests.remove(&request) else {
            return;
        };
        let Some(own) = self.orders.get_mut(&waiting.id) else {
            return;
        };
        match (waiting.amended_from, ok) {
            // The order's own report says it is gone.
            (None, true) => {}
            (None, false) => {
                own.cancel = None;
                events.push(VenueEvent::Rejected(refusal(text, VenueRequest::Cancel)));
            }
            (Some(_), true) => {
                own.amending = false;
                if let Some(venue_ref) = own.venue_ref {
                    let id = waiting.id;
                    let held = VenueNotice::Acknowledged { id, venue_ref };
                    events.push(VenueEvent::Notice(held));
                }
            }
            (Some(previous), false) => {
                own.amending = false;
                own.order.price = previous;
                let mut order = own.order.clone();
                order.quantity = own.left();
                events.push(VenueEvent::Rejected(refusal(text, VenueRequest::Modify)));
                if own.live() {
                    events.push(VenueEvent::Updated(order));
                }
            }
        }
    }

    // --- orders ---------------------------------------------------------------

    /// One order's state, live or from a snapshot.
    fn on_order(&mut self, report: &OrderReport, events: &mut Vec<VenueEvent>) {
        let own = report.id.as_deref().filter(|id| report.own && shaped(id));
        let Some(wire) = own else {
            self.on_foreign(report, events);
            return;
        };
        self.reserve(wire);
        let id = match self.by_wire.get(wire) {
            Some(id) => *id,
            // An earlier run's, and over: nothing here waits for it.
            None if report.status.is_final() => return,
            None => self.adopt(wire, report),
        };
        let watched = self.symbol().map(str::to_owned);
        let Some(own) = self.orders.get_mut(&id) else {
            return;
        };
        let fresh = report.filled.saturating_sub(own.filled);
        if fresh < Decimal::ZERO && !report.status.is_final() {
            // Older than what is already known.
            return;
        }
        own.venue_ref = own.venue_ref.or(report_ref(report));
        let before = own.fate;
        let mut price = None;
        if fresh > Decimal::ZERO {
            let value = value_of(report.filled, report.avg_price);
            price = price_between(own.value, value, fresh);
            own.value = value;
            own.filled = report.filled;
        }
        if before != Fate::Final {
            own.fate = match report.status {
                OrderStatus::Unknown if before == Fate::Dropped => Fate::Dropped,
                OrderStatus::Unknown => Fate::Unknown,
                OrderStatus::Queued if before == Fate::Working => Fate::Working,
                OrderStatus::Queued => Fate::Queued,
                OrderStatus::Working | OrderStatus::PartiallyFilled => Fate::Working,
                _ => Fate::Final,
            };
            let said = match own.order.kind {
                EntryKind::Market => None,
                EntryKind::Limit => report.price,
                EntryKind::Stop => report.stop_price,
            };
            if !own.amending && said.is_some() {
                own.order.price = said;
            }
        }
        let own = own.clone();
        if (before == Fate::Unknown) != (own.fate == Fate::Unknown) {
            self.revision = self.revision.saturating_add(1);
        }
        if own.fate == Fate::Unknown && before != Fate::Unknown {
            let lost = VenueNotice::OutcomeUnknown {
                id: (!own.closing).then_some(id),
            };
            events.push(VenueEvent::Notice(lost));
        }
        if own.fate == Fate::Working
            && before != Fate::Working
            && let Some(venue_ref) = own.venue_ref
        {
            let held = VenueNotice::Acknowledged { id, venue_ref };
            events.push(VenueEvent::Notice(held));
        }
        if fresh > Decimal::ZERO && Some(own.symbol.as_str()) != watched.as_deref() {
            let left = self.left_behind.entry(own.symbol.clone()).or_default();
            *left = left.saturating_add(signed(own.order.side, fresh));
        } else if fresh > Decimal::ZERO && self.baselined {
            let (role, exit) = self.role_of(&own);
            self.fill(own.order.side, fresh, price, role, exit, events);
        }
        if own.fate == Fate::Final && before != Fate::Final {
            self.ended(&own, report, events);
        } else if self.halted
            && own.live()
            && own.cancel.is_none()
            && !own.closing
            && own.order.role == OrderRole::Entry
        {
            // Found alive after the kill switch swept.
            self.send_cancel(id, CancelReason::Flatten);
        }
    }

    /// Never draw an id this run's prefix already carries at the plugin.
    fn reserve(&mut self, wire: &str) {
        let Some((run, sequence)) = wire.rsplit_once('-') else {
            return;
        };
        if run == self.config.run
            && let Ok(sequence) = sequence.parse::<u64>()
        {
            self.next_order = self.next_order.max(sequence.saturating_add(1));
        }
    }

    /// Track an own order this run did not send. What it filled before is in
    /// the position already.
    fn adopt(&mut self, wire: &str, report: &OrderReport) -> OrderId {
        let side = engine_side(report.side);
        let (kind, price) = match report.kind {
            wire::OrderKind::Market => (EntryKind::Market, None),
            wire::OrderKind::Limit => (EntryKind::Limit, report.price),
            wire::OrderKind::Stop => (EntryKind::Stop, report.stop_price),
        };
        let role = match report.role {
            Some(wire::OrderRole::Stop) => OrderRole::StopLoss,
            Some(wire::OrderRole::Target) => OrderRole::TakeProfit,
            _ => OrderRole::Entry,
        };
        let intent = OrderIntent {
            kind,
            price,
            ..OrderIntent::market(side, report.quantity)
        };
        let order = self.new_order(intent, role);
        let id = order.id;
        let own = Tracked {
            wire: wire.to_owned(),
            symbol: report.symbol.clone(),
            order,
            closing: report.role == Some(wire::OrderRole::Close),
            fate: Fate::Sent,
            filled: report.filled,
            value: value_of(report.filled, report.avg_price),
            venue_ref: None,
            cancel: None,
            amending: false,
            sent_ms: self.clock,
            asked_from: 0,
        };
        self.by_wire.insert(wire.to_owned(), id);
        self.orders.insert(id, own);
        id
    }

    fn role_of(&self, own: &Tracked) -> (FillRole, ExitReason) {
        match own.order.role {
            _ if own.closing => (FillRole::Close, self.hand_exit()),
            OrderRole::StopLoss => (FillRole::StopLoss, ExitReason::StopLoss),
            OrderRole::TakeProfit => (FillRole::TakeProfit, ExitReason::TakeProfit),
            OrderRole::Entry => (FillRole::Entry(own.order.id), ExitReason::Reversal),
        }
    }

    fn hand_exit(&self) -> ExitReason {
        if self.halted {
            ExitReason::KillSwitch
        } else {
            ExitReason::Manual
        }
    }

    /// Say how an own order ended, where its fills do not.
    fn ended(&mut self, own: &Tracked, report: &OrderReport, events: &mut Vec<VenueEvent>) {
        let request = if own.closing {
            VenueRequest::Close
        } else {
            VenueRequest::Submit
        };
        match report.status {
            OrderStatus::Rejected => {
                let refused = refusal(report.text.as_deref(), request);
                events.push(VenueEvent::Rejected(refused));
            }
            OrderStatus::Cancelled | OrderStatus::Expired if own.closing => {
                // That much is still open, unless a flatten took it over.
                if own.cancel != Some(CancelReason::Flatten) {
                    let left = own.left().normalize();
                    let text = format!("the close ended with {left} unfilled");
                    events.push(VenueEvent::Rejected(refusal(Some(&text), request)));
                }
            }
            OrderStatus::Cancelled | OrderStatus::Expired => {
                let mut order = own.order.clone();
                order.quantity = own.left();
                let reason = own.cancel.unwrap_or(CancelReason::Venue);
                events.push(VenueEvent::Cancelled { order, reason });
            }
            _ => {}
        }
    }

    /// An order the core did not send: a pending flatten's own close, or
    /// someone else's.
    fn on_foreign(&mut self, report: &OrderReport, events: &mut Vec<VenueEvent>) {
        let reference = report.venue_ref.clone().or_else(|| report.id.clone());
        let flattening = report.role == Some(wire::OrderRole::Close) && !report.own;
        let watched = Some(report.symbol.as_str()) == self.symbol();
        if flattening && let Some(flatten) = self.flattens.get_mut(&report.symbol) {
            let key = reference.unwrap_or_default();
            let (filled, value) =
                (flatten.fills.get(&key).copied()).unwrap_or((Decimal::ZERO, Some(Decimal::ZERO)));
            let fresh = report.filled.saturating_sub(filled);
            if fresh <= Decimal::ZERO {
                return;
            }
            let now = value_of(report.filled, report.avg_price);
            flatten.fills.insert(key, (report.filled, now));
            let side = engine_side(report.side);
            if !watched || !self.baselined || self.booked.is_zero() {
                return;
            }
            if side == reducing_side(self.booked) {
                // It closes the account's position, of which the book's part
                // is all the book may give up.
                let quantity = fresh.min(self.booked.abs());
                let price = price_between(value, now, fresh);
                let exit = self.hand_exit();
                self.fill(side, quantity, price, FillRole::Close, exit, events);
            }
            return;
        }
        if !watched {
            return;
        }
        let key = reference.unwrap_or_else(|| {
            let price = report.price.or(report.stop_price);
            format!("{:?} {:?} {price:?}", report.side, report.kind)
        });
        if report.status.is_final() {
            self.foreign.remove(&key);
        } else {
            self.foreign.insert(key);
        }
    }

    // --- the position -----------------------------------------------------------

    fn on_position(&mut self, said: PositionReport) {
        if Some(said.symbol.as_str()) != self.symbol() {
            return;
        }
        let symbol = said.symbol.clone();
        self.reported = Some(said);
        self.take_average();
        // Its fills may follow; the snapshot shows both at one moment.
        if self.disagrees() && self.snapshots.is_empty() {
            self.ask(&symbol);
        }
    }

    /// Where both agree on the size, the broker's average is the better one.
    fn take_average(&mut self) {
        let Some(said) = self.reported.as_ref().filter(|s| s.net == self.booked) else {
            return;
        };
        if let (Some(average), Some(open)) = (said.avg_price, self.book.position_mut()) {
            if open.avg_price.is_zero() {
                (open.low_price, open.high_price) = (average, average);
            }
            open.avg_price = average;
            self.entry_guessed = false;
        }
    }

    /// A complete snapshot: orders and position of one moment.
    fn on_complete(
        &mut self,
        request: u64,
        symbol: &str,
        rows: &[OrderReport],
        position: PositionReport,
        events: &mut Vec<VenueEvent>,
    ) {
        let missing: Vec<OrderId> = (self.orders.iter())
            .filter(|(_, own)| own.live() && own.symbol == symbol && own.asked_from <= request)
            .filter(|(_, own)| own.fate != Fate::Unknown)
            .filter(|(_, own)| !rows.iter().any(|r| r.id.as_ref() == Some(&own.wire)))
            .map(|(id, _)| *id)
            .collect();
        for id in missing {
            self.mark_unknown(id, events);
        }
        self.refresh_views();
        let net = position.net;
        if Some(symbol) != self.symbol() {
            self.settle_flatten(request, symbol, rows, net, events);
            if net.is_zero() {
                self.left_behind.remove(symbol);
            }
            return;
        }
        self.synced = true;
        if !std::mem::replace(&mut self.baselined, true) {
            self.take_position(&position);
            let orders = self.working.len();
            if !net.is_zero() || orders > 0 {
                let found = VenueNotice::AdoptedAtConnect { net, orders };
                events.push(VenueEvent::Notice(found));
            }
        }
        self.reported = Some(position);
        self.settle_flatten(request, symbol, rows, net, events);
        self.compare(net, events);
        self.take_average();
    }

    /// End the flatten of `symbol` if this snapshot can judge it: nothing is
    /// closing the position any more, whether it is gone or still open.
    fn settle_flatten(
        &mut self,
        request: u64,
        symbol: &str,
        rows: &[OrderReport],
        net: Decimal,
        events: &mut Vec<VenueEvent>,
    ) {
        let judged = (self.flattens.get(symbol)).and_then(|flatten| flatten.judged_from);
        if judged.is_none_or(|from| request < from) {
            return;
        }
        let at_work = |row: &OrderReport| {
            let id = row.id.as_ref().and_then(|id| self.by_wire.get(id));
            let own = id.and_then(|id| self.orders.get(id));
            !row.status.is_final()
                && !own.is_some_and(|own| own.fate == Fate::Dropped)
                && (net.is_zero() || engine_side(row.side) == reducing_side(net))
                && (row.own
                    || row.role == Some(wire::OrderRole::Close)
                    || row.kind == wire::OrderKind::Market)
        };
        if rows.iter().any(at_work) {
            return;
        }
        let refused = (self.flattens.remove(symbol)).is_some_and(|flatten| flatten.refused);
        if Some(symbol) == self.symbol() && self.towards_zero(net) {
            self.close_unexplained(net, FLATTEN_CLOSED, events);
        }
        if !net.is_zero() && !refused {
            let left = refusal(Some(FLATTEN_LEFT_OPEN), VenueRequest::Close);
            events.push(VenueEvent::Rejected(left));
        }
    }

    /// The book against a complete snapshot's position, once nothing sent is
    /// still to be answered. Only what two in a row show is acted on.
    fn compare(&mut self, net: Decimal, events: &mut Vec<VenueEvent>) {
        let Some(symbol) = self.symbol().map(str::to_owned) else {
            return;
        };
        if self.answers_due() || self.flattens.contains_key(&symbol) || self.position_inferred() {
            self.persisting = Persisting::default();
            return;
        }
        let line = |net| vec![PositionLine { ticket: None, net }];
        let expected = Expected {
            positions: line(self.booked),
            orders: Vec::new(),
        };
        let observed = Observed {
            watched: symbol,
            positions: line(net),
            ..Observed::default()
        };
        let mut found = self.persisting.observe(reconcile(&expected, &observed));
        if !found.is_empty() && self.towards_zero(net) {
            self.close_unexplained(net, CLOSED_ELSEWHERE, events);
            found.clear();
        }
        if found != self.unreconciled {
            self.revision = self.revision.saturating_add(1);
            self.unreconciled = found;
        }
    }

    /// `net` is less of the very position the book holds.
    fn towards_zero(&self, net: Decimal) -> bool {
        net.abs() < self.booked.abs() && (net.is_zero() || same_sign(net, self.booked))
    }

    /// Bring the book down to `net` with no fill to explain it: said, counted
    /// at an estimated price, and never booked as a round trip.
    fn close_unexplained(&mut self, net: Decimal, why: &str, events: &mut Vec<VenueEvent>) {
        let gone = self.booked.saturating_sub(net);
        let fill = Fill {
            timestamp_ms: self.mark.ms,
            agg_id: self.mark.agg_id,
            side: reducing_side(self.booked),
            price: self.guess().unwrap_or_default(),
            quantity: gone.abs(),
            role: FillRole::Close,
        };
        self.booked = net;
        self.fill_unbooked(&fill, why, events);
    }

    /// The best price at hand for something the plugin gave none for.
    fn guess(&self) -> Option<Decimal> {
        self.last.or(self.mark.price)
    }

    /// Fold one own execution into the book. Without a price from the broker
    /// on both ends, the round trip is reported and not booked.
    fn fill(
        &mut self,
        side: Side,
        quantity: Decimal,
        price: Option<Decimal>,
        role: FillRole,
        exit: ExitReason,
        events: &mut Vec<VenueEvent>,
    ) {
        self.booked = self.booked.saturating_add(signed(side, quantity));
        let fill = Fill {
            timestamp_ms: self.mark.ms,
            agg_id: self.mark.agg_id,
            side,
            price: price.or(self.guess()).unwrap_or_default(),
            quantity,
            role,
        };
        events.push(VenueEvent::Filled(fill));
        let reduces = self.book.position().is_some_and(|open| open.side != side);
        if price.is_none() || (reduces && self.entry_guessed) {
            self.fill_unbooked(&fill, UNPRICED_FILL, events);
            return;
        }
        if let Some(trade) = self.book.fill(&fill, exit, None) {
            let mode = self.account.as_ref().map(|facts| facts.trade_mode);
            events.push(VenueEvent::Closed {
                trade,
                broker_account: Some(mode.unwrap_or(TradeMode::Unknown)),
            });
        }
    }

    /// Move the position without booking a round trip, and say what closed.
    fn fill_unbooked(&mut self, fill: &Fill, why: &str, events: &mut Vec<VenueEvent>) {
        let mut scratch = Book::off_tape();
        scratch.set_position(self.book.take_position());
        let closed = scratch.fill(fill, ExitReason::Manual, None);
        self.book.set_position(scratch.take_position());
        if let Some(trade) = closed {
            let known = !self.entry_guessed && !fill.price.is_zero();
            events.push(VenueEvent::Notice(VenueNotice::UnattributedClose {
                side: fill.side,
                volume: trade.quantity,
                price: fill.price,
                reason: why.to_owned(),
                pnl_points: known.then_some(trade.pnl_points),
            }));
        }
        match self.book.position() {
            None => self.entry_guessed = false,
            // Opened or added to at a price nobody gave.
            Some(open) if open.side == fill.side => self.entry_guessed = true,
            Some(_) => {}
        }
    }

    /// Take the plugin's position as the book's own start.
    pub(super) fn take_position(&mut self, said: &PositionReport) {
        self.booked = said.net;
        self.entry_guessed = !said.net.is_zero() && said.avg_price.is_none();
        if said.net.is_zero() {
            self.book.set_position(None);
            return;
        }
        let avg_price = said.avg_price.or(self.guess()).unwrap_or_default();
        self.book.set_position(Some(Position {
            side: reducing_side(said.net).opposite(),
            quantity: said.net.abs(),
            avg_price,
            opened_ms: self.mark.ms,
            opened_agg_id: self.mark.agg_id,
            low_price: avg_price,
            high_price: avg_price,
            stop_loss: None,
            take_profit: None,
            origin: None,
        }));
    }
}

/// Whether `id` has the shape of a core's order id, `<run>-<sequence>`.
fn shaped(id: &str) -> bool {
    id.rsplit_once('-').is_some_and(|(run, sequence)| {
        !run.is_empty()
            && sequence.bytes().all(|byte| byte.is_ascii_digit())
            && sequence.parse::<u64>().is_ok()
    })
}

fn report_ref(report: &OrderReport) -> Option<u64> {
    report.venue_ref.as_deref()?.parse().ok()
}

fn engine_side(side: wire::OrderSide) -> Side {
    match side {
        wire::OrderSide::Buy => Side::Buy,
        wire::OrderSide::Sell => Side::Sell,
    }
}

fn signed(side: Side, quantity: Decimal) -> Decimal {
    match side {
        Side::Buy => quantity,
        Side::Sell => -quantity,
    }
}

/// What `filled` cost at `average`; `None` when the plugin gave no average.
fn value_of(filled: Decimal, average: Option<Decimal>) -> Option<Decimal> {
    if filled.is_zero() {
        return Some(Decimal::ZERO);
    }
    filled.checked_mul(average?)
}

/// The price of the quantity filled between two cumulative values.
fn price_between(before: Option<Decimal>, now: Option<Decimal>, fresh: Decimal) -> Option<Decimal> {
    let price = now?.checked_sub(before?)?.checked_div(fresh)?;
    (price > Decimal::ZERO).then(|| price.round_dp(PRICE_PLACES).normalize())
}

/// A plugin's sentence without control characters, cut to a readable length;
/// `None` when nothing is left of it.
pub(super) fn clean(text: Option<&str>) -> Option<String> {
    let kept = text?.trim().chars().take(SENTENCE_CHARS);
    let sentence: String = kept.map(|c| if c.is_control() { ' ' } else { c }).collect();
    (!sentence.is_empty()).then_some(sentence)
}
