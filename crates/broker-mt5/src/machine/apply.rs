//! What the bridge says, folded into the venue: the link's hello, each
//! reply, each pushed state and the deals inside it.

use quantick_engine::Side;
use quantick_trading::broker::HaltedAccount;
use quantick_trading::reconcile::{self, Expected, Observed, Persisting, SymbolSummary};
use quantick_trading::{
    Bracket, CancelReason, EntryKind, ExitReason, Fill, FillRole, Order, OrderId, OrderRole,
    Position, RejectReason, VenueEvent, VenueNotice, VenueRequest, VenueText, signed_points,
};
use rust_decimal::Decimal;

use super::{
    BrokerCore, ForeignExposure, ForeignOrder, ForeignPosition, LinkState, NOT_NETTING,
    OwnElsewhere, Pending, Unanswered, accepted,
    exit::{Closing, is_whole, unsure},
    kill::name_of,
    signed,
};
use crate::account::facts_from_line;
use crate::wire::{
    self, ClosedOrderLine, DealLine, EXEC_SCHEMA_VERSION, Inbound, OrderLine, PositionLine, Reply,
    Request, State,
};

/// A cancel waited for the ticket of an order whose answer named none.
const CANCEL_NOT_SENT: VenueEvent = VenueEvent::Notice(VenueNotice::NotSent {
    request: VenueRequest::Cancel,
});

pub(super) const NOT_COUNTED: VenueEvent = VenueEvent::Notice(VenueNotice::CloseNotCounted);

impl BrokerCore {
    /// Fold one line from the bridge into the venue.
    pub fn on_line(&mut self, line: &str) -> Vec<VenueEvent> {
        self.silence.heard = true;
        let reads = self.state_reads;
        let Some(inbound) = wire::decode(line) else {
            self.malformed_lines = self.malformed_lines.saturating_add(1);
            return Vec::new();
        };
        let mut events = self.drop_old_exit();
        if self.silence.stalled && !matches!(inbound, Inbound::ExecHello { .. }) {
            // The bridge that went silent speaks again on the same socket.
            self.silence.stalled = false;
            self.link = LinkState::Up;
            events.push(VenueEvent::Notice(VenueNotice::LinkRestored));
            self.ask_halt_again();
            if self.deals.reread.is_some() {
                // Its answer went with the requests given up on.
                self.read_again();
            }
        }
        events.extend(match inbound {
            Inbound::ExecHello {
                schema,
                instance,
                halts_by_account,
            } => {
                self.kill.by_account = halts_by_account;
                self.on_hello(schema, instance)
            }
            Inbound::Reply(reply) => self.on_reply(&reply),
            Inbound::State(state) => self.on_state(&state),
            // The link drops next; the transport reports that on its own.
            Inbound::Bye { .. } => Vec::new(),
        });
        let read = self.state_reads != reads;
        events.extend(self.finish_exit(read));
        events.extend(read.then(|| self.say_dropped()).flatten());
        // Last: a surface with room for one notice shows that one.
        events.extend(self.say_uncounted());
        events
    }

    /// The bridge's socket closed. Reads stay as they were, stale.
    pub fn on_disconnected(&mut self) -> Vec<VenueEvent> {
        self.has_state = false;
        self.count_absent_anew();
        self.silence.stalled = false;
        if self.link != LinkState::Up {
            return Vec::new();
        }
        self.link = LinkState::Lost;
        // What has no answer yet is in doubt from here on.
        self.recon.revision += 1;
        vec![VenueEvent::Notice(VenueNotice::LinkLost)]
    }

    fn on_hello(&mut self, schema: u32, instance: String) -> Vec<VenueEvent> {
        self.has_state = false;
        self.silence.stalled = false;
        if schema != EXEC_SCHEMA_VERSION {
            // Never written to: a request in a shape the bridge does not
            // read could be read as some other request.
            self.incompatible = true;
            return Vec::new();
        }
        self.incompatible = false;
        // A new connection sends the whole deal window by itself.
        self.deals.pushed = false;
        self.deals.reread = None;
        let mut events = Vec::new();
        let same_bridge = self.instance.as_deref() == Some(instance.as_str());
        if same_bridge {
            for request in self.requests.values_mut() {
                request.sent = self.silence.clock;
                request.asked_again = true;
            }
            // The bridge still remembers every reply it gave, so a request
            // whose reply was lost is asked about again, same id, for that
            // answer only: one the bridge never received comes back
            // `unknown` instead of executing now, after the trader may have
            // stood down.
            self.outbox.extend(
                self.requests
                    .values()
                    .map(|request| wire::replay_only(&request.line))
                    .filter(|line| !line.is_empty()),
            );
        } else {
            // The old process may still be sending what it was asked.
            let asked: Vec<_> = (self.requests.iter())
                .map(|(number, request)| (*number, request.pending.clone()))
                .collect();
            for (number, pending) in &asked {
                self.doubt_answer(*number, pending);
            }
            self.abandon_unanswered(&mut events);
        }
        self.instance = Some(instance);
        if self.link == LinkState::Lost {
            events.push(VenueEvent::Notice(VenueNotice::LinkRestored));
        }
        self.link = LinkState::Up;
        self.queue(
            Pending::Watch,
            &Request::Watch {
                symbol: self.config.symbol.clone(),
            },
        );
        // A resume abandoned on a reconnect was never answered, so the latch
        // stays on and the halt is asked again.
        self.ask_halt_again();
        events
    }

    /// A new bridge process has no memory of what the old one answered, so
    /// resending could execute a request twice; a silent one may answer late
    /// or never. Each one is dropped and reported as of unknown outcome; the
    /// next state shows what happened.
    pub(super) fn abandon_unanswered(&mut self, events: &mut Vec<VenueEvent>) {
        for (_, request) in std::mem::take(&mut self.requests) {
            self.abandon(request.pending, events);
        }
    }

    /// Stop waiting for one request whose outcome this side cannot know.
    pub(super) fn abandon(&mut self, pending: Pending, events: &mut Vec<VenueEvent>) {
        self.doubt_exit();
        let request = pending.request();
        let mut uncancelled = false;
        let id = match pending {
            Pending::Watch | Pending::Halt | Pending::Resume => return,
            Pending::Submit(id) => {
                self.doubt_order(id, 0);
                self.remove_own(id);
                uncancelled = self.cancel_on_ack.remove(&id).is_some();
                Some(id)
            }
            Pending::Cancel { id, .. } => Some(id),
            Pending::Modify { id, .. } => {
                self.changing.remove(&id);
                Some(id)
            }
            Pending::PositionStops { .. } => {
                self.stops_pending = false;
                None
            }
            Pending::Close { .. } => None,
        };
        events.extend(
            request.map(|request| VenueEvent::Notice(VenueNotice::OutcomeUnknown { request, id })),
        );
        events.extend(uncancelled.then_some(CANCEL_NOT_SENT));
    }

    /// Take an own order out of the working list or the in-flight entries.
    fn remove_own(&mut self, id: OrderId) -> Option<Order> {
        self.ids.retired.insert(id);
        self.doubts.end(id);
        self.forget_submit(id);
        if let Some(index) = self.working.iter().position(|order| order.id == id) {
            return Some(self.working.remove(index));
        }
        let index = self.entries.iter().position(|order| order.id == id)?;
        Some(self.entries.remove(index))
    }

    fn on_reply(&mut self, reply: &Reply) -> Vec<VenueEvent> {
        let Some(number) = (reply.id.as_deref()).and_then(|id| self.request_number(id)) else {
            return Vec::new();
        };
        self.close_answered(number, reply);
        // A reply nobody is waiting for — a repeat of one already handled —
        // changes nothing but a doubt about its order. That is the other half
        // of the bridge's memory.
        let Some(request) = self.requests.remove(&number) else {
            return self.late_answer(reply);
        };
        if (self.deals.reread.as_ref()).is_some_and(|reread| reread.answer == number) {
            self.deals.reread = None;
            self.deals.relisted = true;
        }
        if reply.unknown {
            if let Pending::Submit(id) = request.pending {
                // Never executed, and never will be: it is not live.
                self.doubts.end(id);
            }
            let not_sent = (request.pending.request())
                .map(|request| VenueEvent::Notice(VenueNotice::NotSent { request }));
            self.abandon(request.pending, &mut Vec::new());
            return not_sent.into_iter().collect();
        }
        // The bridge's latch refused it: this side is latched too.
        self.kill.latched |= reply.code.as_deref() == Some(wire::KILL_HALTED);
        let refusal = refusal(reply, request.pending.request());
        // First, so that the lock knows its close was not sent before it hears
        // of a refusal.
        let mut events: Vec<_> = (self.refused_over_account(reply, &request).into_iter()).collect();
        let ok = accepted(reply.retcode);
        let unticketed = ok && reply.order == 0;
        let unsure = unsure(reply);
        if unsure || (unticketed && matches!(request.pending, Pending::Close { .. })) {
            self.doubt_answer(number, &request.pending);
        }
        match request.pending {
            Pending::Watch => {}
            Pending::Halt => {
                if reply.halted == Some(true) {
                    self.kill.bridge = true;
                    // Halted again since, as a lost link asks for: not clear.
                    self.kill.resume_answered.take_if(|resume| *resume < number);
                }
                self.kill.durable = reply.durable;
            }
            Pending::Resume if reply.halted == Some(false) => {
                // A resume sent before the latest halt clears nothing.
                if number >= self.kill.halted_from {
                    self.kill.resume_answered = Some(number);
                }
            }
            Pending::Submit(id) if ok => {
                if reply.order != 0 {
                    self.ids.bind(id, reply.order);
                    events.push(VenueEvent::Notice(VenueNotice::Acknowledged {
                        id,
                        venue_ref: reply.order,
                    }));
                    if let Some(reason) = self.cancel_on_ack.remove(&id) {
                        self.cancel_working(id, reason);
                    }
                } else {
                    // Still waited for, and given up on like the unanswered.
                    // No line: there is nothing left to ask again.
                    let waiting = Unanswered {
                        line: String::new(),
                        ..request
                    };
                    self.requests.insert(number, waiting);
                }
            }
            Pending::Submit(id) => {
                events.push(if unsure {
                    self.doubt_order(id, reply.order);
                    VenueEvent::Notice(VenueNotice::OutcomeUnknown {
                        request: VenueRequest::Submit,
                        id: Some(id),
                    })
                } else {
                    VenueEvent::Rejected(refusal)
                });
                self.remove_own(id);
                let uncancelled = self.cancel_on_ack.remove(&id).is_some();
                events.extend((unsure && uncancelled).then_some(CANCEL_NOT_SENT));
            }
            Pending::Cancel { id, reason } if ok => {
                if let Some(order) = self.remove_own(id) {
                    self.note_cancelled(&order);
                    events.push(VenueEvent::Cancelled { order, reason });
                }
            }
            Pending::Modify { id, .. } if ok => {
                self.changing.remove(&id);
                if let Some(ticket) = self.ids.ticket(id) {
                    events.push(VenueEvent::Notice(VenueNotice::Acknowledged {
                        id,
                        venue_ref: ticket,
                    }));
                }
            }
            Pending::Modify { id, previous } => {
                self.changing.remove(&id);
                events.push(VenueEvent::Rejected(refusal));
                if let Some(order) = self.working.iter_mut().find(|order| order.id == id) {
                    *order = (*previous).clone();
                    events.push(VenueEvent::Updated(*previous));
                }
            }
            Pending::PositionStops { .. } if ok => self.stops_pending = false,
            Pending::PositionStops { previous } => {
                self.stops_pending = false;
                events.push(VenueEvent::Rejected(refusal));
                if let Some(position) = self.book.position_mut() {
                    (position.stop_loss, position.take_profit) = previous;
                    events.push(VenueEvent::BracketSet {
                        stop_loss: previous.0,
                        take_profit: previous.1,
                    });
                }
            }
            Pending::Close { side, volume, of } if ok && reply.order != 0 => {
                // After a new link its deals may come before this answer.
                let filled = self.recon.filled.get(&reply.order).copied();
                let volume = volume - filled.unwrap_or_default();
                let here = of == self.view_key();
                let left = of.filter(|_| !here).and_then(|of| self.left.get_mut(&of));
                // An asset left with no view kept has nothing to size.
                let (closing, tickets) = match left {
                    Some(view) => (&mut view.closing, &mut view.close_tickets),
                    None if here => (&mut self.closing, &mut self.close_tickets),
                    None => return events,
                };
                if volume > Decimal::ZERO {
                    let close = Closing {
                        side,
                        left: volume,
                        filled: false,
                    };
                    closing.insert(reply.order, close);
                }
                tickets.insert(reply.order);
            }
            Pending::Close { side, volume, of } if ok => {
                if of == self.view_key() {
                    self.follow_unticketed(number, side, volume);
                }
            }
            Pending::Resume => {
                if number >= self.kill.halted_from {
                    self.kill.kept = Some(reply.error.clone().unwrap_or_default());
                }
                events.push(VenueEvent::Rejected(refusal));
            }
            Pending::Close { of, .. } => {
                if !unsure {
                    self.keep_unsent(of, refusal.to_string(), self.flattens);
                }
                events.push(VenueEvent::Rejected(refusal));
            }
            Pending::Cancel { .. } => {
                events.push(VenueEvent::Rejected(refusal));
            }
        }
        events
    }

    fn on_state(&mut self, state: &State) -> Vec<VenueEvent> {
        // Account-wide, so read whatever symbol the state is for.
        self.kill_on_state(state);
        if state.symbol != self.config.symbol {
            return Vec::new();
        }
        let mut events = Vec::new();
        let (pushed, was_out) = (self.deals.pushed, self.account.is_none());
        let changed = self.apply_account(state, &mut events);
        self.deals.pushed = true;
        if self.account.is_some() {
            if pushed && (was_out || changed) {
                self.read_again();
            }
            if self.awaits_reread(state, &mut events) {
                return events;
            }
        } else {
            // Out again: the next log-in asks anew.
            self.deals.reread = None;
        }
        self.state_reads += 1;
        let relisted = self.account.is_some() && std::mem::take(&mut self.deals.relisted);
        let back = self.recall_view();
        self.closing.retain(|_, close| !close.filled);
        let seen = self.deals.seen.len();
        // Logged out, a state lists nothing: no baseline for the log-in.
        let baseline = !self.deals.baselined && self.account.is_some();
        if self.deals.baselined && self.account.is_some() {
            let mut news: Vec<_> = state.deals.iter().collect();
            news.retain(|deal| self.deals.seen.insert(deal.ticket));
            self.apply_deals(&news, &mut events);
        } else if baseline {
            self.deals.seen.extend(state.deals.iter().map(|d| d.ticket));
            // History, but for an exit sent before this read.
            let news = self.unread_deals(&state.deals);
            let old = |deal: &&DealLine| news.iter().all(|new| new.ticket != deal.ticket);
            let before = state.deals.iter().filter(old).map(|deal| deal.order);
            self.deals.before.extend(before);
            if self.exit_waits() {
                self.recon.proof.count_listed();
            }
            self.apply_deals(&news, &mut events);
            self.deals.baselined = true;
            self.recon.booked = self.observed(state).positions.iter().map(|p| p.net).sum();
            self.prove_from(self.recon.booked, None);
        }
        if self.account.is_some() {
            self.closes_read();
            self.loose.just_cancelled.clear();
            // Beside no account, a list says nothing: what was read last stays.
            self.foreign = ForeignExposure::default();
            self.apply_positions(&state.positions);
            if self.position_ticket.is_none() {
                // No fill takes a close of all of it to zero: flat after one,
                // it is done.
                let filled = &self.recon.filled;
                (self.closing)
                    .retain(|ticket, close| !(is_whole(close.left) && filled.contains_key(ticket)));
            }
            self.apply_orders(&state.orders, &state.deals);
        }
        if baseline {
            self.deals.before.append(&mut self.ids.adopted);
        } else if back {
            // The orders shown again are expected from here on; one known by a
            // deal alone still has a rest of unknown size.
            for order in &self.working {
                if let Some(ticket) = self.ids.ticket(order.id) {
                    self.ids.adopted.remove(&ticket);
                }
            }
        }
        // The position is read before the deals: new ones may not be in it.
        let whole = self.account.is_some() && self.deals.seen.len() == seen;
        if baseline && self.position_unknown() {
            self.deals.unbased = true;
        } else if baseline || (self.deals.unbased && whole && !self.position_unknown()) {
            if std::mem::take(&mut self.deals.unbased) {
                self.recon.booked = self.shown_net();
                self.prove_from(self.recon.booked, self.position_ticket);
                if self.position_ticket.is_none() && !self.is_unlisted() {
                    // Its size was never read, so nothing can show that it closed.
                    self.drop_exit(&mut events);
                }
            }
            self.recon.made = self.book.position().cloned();
            let (net, orders) = (self.recon.booked, self.working.len());
            let adopted = VenueEvent::Notice(VenueNotice::AdoptedAtConnect { net, orders });
            events.extend((!net.is_zero() || orders > 0).then_some(adopted));
        }
        if self.account.is_some() {
            self.apply_closed_orders(&state.closed_orders, &mut events);
        }
        // After the closed ones: what was cancelled is said to be.
        let used_up = self.drop_filled(&state.orders);
        if relisted || back {
            // The bridge follows no order from before the re-read or the return.
            let gone = self.unlisted(&state.orders);
            if used_up || !gone.is_empty() {
                // One may have filled in the middle of this read.
                self.doubt_exit();
            }
            self.apply_closed_orders(&gone, &mut events);
        }
        self.settle_doubts(state);
        self.settle_closes(state);
        self.note_absent(&state.orders);
        self.note_torn(!baseline && self.deals.seen.len() != seen);
        self.recon.elsewhere_unknown = state.own_elsewhere_unknown;
        self.recon.lists_unread = state.lists_unread;
        let before = std::mem::take(&mut self.recon.elsewhere);
        self.recon.elsewhere = (state.own_elsewhere.iter())
            .map(|line| OwnElsewhere {
                symbol: line.symbol.clone(),
                net_volume: wire::decimal(&line.net_volume),
                positions: line.positions,
                orders: line.orders,
            })
            .collect();
        if self.account.is_some() && !self.recon.elsewhere_unknown {
            self.listed_open_on();
        }
        let unread = self
            .recon
            .elsewhere
            .iter()
            // Once per unreadable line, not again on every push of it.
            .filter(|line| line.net_volume.is_none() && !before.contains(line));
        self.malformed_lines = self.malformed_lines.saturating_add(unread.count());
        let in_flight = (self.requests.values()).any(|r| r.pending.request().is_some());
        let idle = !in_flight && self.entries.is_empty() && self.closing.values().all(|c| c.filled);
        let read = self.account.is_some()
            && !self.account_unread()
            && !self.position_unknown()
            && !self.deals.unbased;
        self.recon.paused = !(self.has_state && idle && read);
        if self.recon.paused {
            // Two transients either side of a skip are not one that persists.
            self.recon.persisting = Persisting::default();
        } else {
            self.reconcile(state);
        }
        self.has_state = true;
        events
    }

    /// Compare the deal-booked position and the tickets this session placed
    /// with the broker's own lines.
    fn reconcile(&mut self, state: &State) {
        let order = |o: &Order| {
            let ticket = (self.ids.ticket(o.id)).filter(|t| !self.ids.adopted.contains(t))?;
            let (side, volume, price) = (o.side, o.quantity, o.price?);
            Some(reconcile::OrderLine {
                ticket,
                side,
                volume,
                price,
            })
        };
        let (ticket, net) = (self.position_ticket, self.recon.booked);
        let expected = Expected {
            positions: vec![reconcile::PositionLine { ticket, net }],
            orders: self.working.iter().filter_map(order).collect(),
        };
        let found = reconcile::reconcile(&expected, &self.observed(state));
        // An ack holds while its mismatch is seen, through states not compared.
        self.recon.acked.retain(|m| found.contains(m));
        let persisting = self.recon.persisting.observe(found);
        self.recon.revision += u64::from(persisting != self.recon.unreconciled);
        self.recon.unreconciled = persisting;
    }

    /// The broker's own lines in `state`, and its own exposure elsewhere.
    fn observed(&self, state: &State) -> Observed {
        let magic = self.config.magic;
        let position = |l: &PositionLine| {
            (l.magic == magic).then_some(())?;
            let net = signed(wire::side(&l.side)?, wire::decimal(&l.volume)?);
            Some(reconcile::PositionLine {
                ticket: Some(l.ticket),
                net,
            })
        };
        let order = |l: &OrderLine| {
            (l.magic == magic).then_some(())?;
            let (side, volume) = (wire::side(&l.side)?, wire::decimal(&l.volume)?);
            let (ticket, price) = (l.ticket, wire::decimal(&l.price)?);
            Some(reconcile::OrderLine {
                ticket,
                side,
                volume,
                price,
            })
        };
        let elsewhere = |l: &OwnElsewhere| SymbolSummary {
            symbol: l.symbol.clone(),
            net: l.net_volume.unwrap_or_default(),
            positions: l.positions,
            orders: l.orders,
        };
        Observed {
            watched: self.config.symbol.clone(),
            positions: state.positions.iter().filter_map(position).collect(),
            orders: state.orders.iter().filter_map(order).collect(),
            elsewhere: self.recon.elsewhere.iter().map(elsewhere).collect(),
        }
    }

    /// Answers whether another account than the last known one is logged in.
    fn apply_account(&mut self, state: &State, events: &mut Vec<VenueEvent>) -> bool {
        let Some(line) = &state.account else {
            self.remember_view();
            // Logged out: nothing can be traded, but who it was is kept so a
            // log-in to someone else is still seen as a change.
            self.account = None;
            return false;
        };
        let facts = facts_from_line(line);
        let changed = self
            .known_account
            .as_ref()
            .is_some_and(|known| !known.same_account(&facts));
        if changed {
            self.drop_exit(events);
            events.extend(self.cancels_not_sent());
            self.forget_symbol_view();
            self.deals.baselined = false;
            self.recon.listed.clear();
            events.push(VenueEvent::Notice(VenueNotice::AccountChanged));
        }
        let was_refused = self
            .account
            .as_ref()
            .is_some_and(|account| !account.margin_mode.nets());
        if !facts.margin_mode.nets() && (changed || !was_refused) {
            events.push(VenueEvent::Notice(VenueNotice::AccountRefused(NOT_NETTING)));
        }
        self.known_account = Some(facts.clone());
        self.account = Some(facts);
        changed
    }

    /// The cancels that still wait for a ticket, about to be forgotten with the
    /// account they were asked on.
    fn cancels_not_sent(&self) -> Vec<VenueEvent> {
        let made_for = self.known_account.as_ref().map(name_of);
        (self.working.iter())
            .filter(|order| self.cancel_on_ack.contains_key(&order.id))
            .map(|order| self.cancel_not_sent(order, made_for.as_ref()))
            .collect()
    }

    fn cancel_not_sent(&self, order: &Order, made_for: Option<&HaltedAccount>) -> VenueEvent {
        let (id, side, volume) = (order.id, order.side.as_str(), order.quantity);
        let price = (order.price).map_or(String::new(), |price| format!(" @ {price}"));
        let symbol = &self.config.symbol;
        VenueEvent::Notice(VenueNotice::CancelNotSent {
            order: format!("order {id} ({side} {volume} {symbol}{price})"),
            made_for: made_for.map_or("no known account".to_owned(), account_text),
        })
    }

    /// The bridge refused `request` over the account. An exit it was part of
    /// waits no more: it is not finished later without the trader.
    fn refused_over_account(&mut self, reply: &Reply, request: &Unanswered) -> Option<VenueEvent> {
        let code = reply.code.as_deref()?;
        let what = (request.pending.request()).filter(|_| wire::ACCOUNT_REFUSED.contains(&code))?;
        let made_for = request.made_for.as_ref();
        if matches!(what, VenueRequest::Cancel | VenueRequest::Close)
            && made_for == self.known_account.as_ref().map(name_of).as_ref()
        {
            // The Trading panel keeps it: the toast is for what was refused.
            self.drop_exit(&mut Vec::new());
        }
        if let Pending::Cancel { id, .. } = request.pending
            && let Some(order) = self.working.iter().find(|order| order.id == id)
        {
            return Some(self.cancel_not_sent(order, made_for));
        }
        Some(VenueEvent::Notice(VenueNotice::OtherAccount {
            request: what,
            made_for: made_for.map(account_text),
            logged_in: reply.logged_in.as_ref().map(account_text),
            exit: request.exit,
        }))
    }

    pub(super) fn apply_positions(&mut self, lines: &[PositionLine]) {
        let (mut own, mut unread) = (None, None);
        for line in lines {
            let of = line.magic == self.config.magic;
            let volume = wire::decimal(&line.volume);
            // A stop or target there and not read is not "none".
            let stops = [&line.sl, &line.tp].map(|at| at.as_deref().map(wire::decimal));
            let (Some(side), Some(quantity), Some(avg_price), false) = (
                wire::side(&line.side),
                // An open position of nothing was not read.
                volume.filter(|volume| !of || *volume > Decimal::ZERO),
                wire::decimal(&line.price_open),
                of && stops.contains(&Some(None)),
            ) else {
                // One rule for all: without the price it has no result and no
                // stop to judge either.
                unread = unread.or(of.then_some(line.ticket));
                continue;
            };
            if of {
                own = Some((line, side, quantity, avg_price));
            } else {
                self.foreign.positions.push(ForeignPosition {
                    ticket: line.ticket,
                    side,
                    quantity,
                    avg_price,
                    magic: line.magic,
                });
            }
        }
        let was_unknown = self.position_unknown();
        let Some((line, side, quantity, avg_price)) = own.filter(|_| unread.is_none()) else {
            self.book.set_position(None);
            self.position_ticket = unread;
            self.stops_pending = false;
            if unread.is_none() {
                self.recon.proof.listed(Decimal::ZERO, self.recon.booked);
            }
            return;
        };
        // Read again, it opened when the deals say it did.
        let made = self.recon.made.clone().filter(|_| was_unknown);
        let previous = (self.book.take_position().or(made)).filter(|open| open.side == side);
        let mut position = Position {
            side,
            quantity,
            avg_price,
            opened_ms: previous
                .as_ref()
                .map_or(self.mark.ms, |open| open.opened_ms),
            opened_agg_id: previous
                .as_ref()
                .map_or(self.mark.agg_id, |open| open.opened_agg_id),
            low_price: previous.as_ref().map_or(avg_price, |open| open.low_price),
            high_price: previous.as_ref().map_or(avg_price, |open| open.high_price),
            stop_loss: line.sl.as_deref().and_then(wire::decimal),
            take_profit: line.tp.as_deref().and_then(wire::decimal),
            origin: None,
        };
        position.observe(avg_price);
        if self.stops_pending
            && let Some(open) = previous
        {
            // A change is on its way: show it, not the snapshot taken
            // before the broker saw it.
            position.stop_loss = open.stop_loss;
            position.take_profit = open.take_profit;
        }
        self.book.set_position(Some(position));
        self.position_ticket = Some(line.ticket);
        self.recon.held.insert(line.ticket, avg_price);
        if let Some(identifier) = line.identifier {
            self.recon.held.insert(identifier, avg_price);
        }
        let (shown, booked) = (self.shown_net(), self.recon.booked);
        self.recon.proof.listed_as(line.ticket, shown, booked);
    }

    pub(super) fn apply_orders(&mut self, lines: &[OrderLine], deals: &[DealLine]) {
        self.forget_unclaimed();
        for line in lines {
            let (Some(quantity), Some(price)) =
                (wire::decimal(&line.volume), wire::decimal(&line.price))
            else {
                continue;
            };
            let side = wire::side(&line.side);
            if line.magic != self.config.magic {
                self.foreign.orders.push(ForeignOrder {
                    ticket: line.ticket,
                    side,
                    kind: line.kind.clone(),
                    quantity,
                    price,
                    magic: line.magic,
                });
                continue;
            }
            let kind = match line.kind.as_str() {
                "limit" => EntryKind::Limit,
                "stop" | "stop_limit" => EntryKind::Stop,
                // A market order or a close in flight: answered by its deal.
                _ => {
                    self.note_market_order(line, side, quantity);
                    continue;
                }
            };
            let Some(side) = side else { continue };
            let bracket = Bracket::whole(
                line.sl.as_deref().and_then(wire::decimal),
                line.tp.as_deref().and_then(wire::decimal),
            );
            let id = match self.ids.order(line.ticket) {
                Some(id) if self.ids.retired.contains(&id) => continue,
                Some(id) => id,
                None => self.adopt(line.ticket),
            };
            let placed_ms = self.mark.ms;
            let Some(order) = self.working.iter_mut().find(|order| order.id == id) else {
                if self.entries.iter().any(|order| order.id == id) {
                    continue;
                }
                self.ids.left.entry(id).or_insert(quantity);
                self.working.push(broker_order(
                    id, side, kind, price, quantity, bracket, placed_ms,
                ));
                self.cancel_late(id);
                continue;
            };
            // Either may be behind by a fill: the line is read before the
            // deals, and a deal can be written after the line shows it.
            let left = self.ids.left.entry(id).or_insert(quantity);
            order.quantity = if !self.ids.sent.contains(&id) {
                // Its first size is not known: the list has the last word.
                if deals.iter().all(|deal| deal.order != line.ticket) {
                    *left = quantity;
                }
                quantity
            } else {
                quantity.min(*left)
            };
            if self.changing.contains(&id) {
                continue;
            }
            order.side = side;
            order.kind = kind;
            order.price = Some(price);
            order.bracket = bracket;
        }
    }

    /// An order of an earlier session that the deals used up ends when the
    /// broker stops listing it. A terminal logged out lists nothing, which
    /// says nothing. Answers whether one ended.
    fn drop_filled(&mut self, listed: &[OrderLine]) -> bool {
        if self.account.is_none() {
            return false;
        }
        let gone = |id: &OrderId| {
            let left = self.ids.left.get(id);
            left.is_some_and(|left| *left <= Decimal::ZERO)
                && (listed.iter()).all(|line| self.ids.order(line.ticket) != Some(*id))
        };
        let over: Vec<OrderId> = (self.working.iter().map(|order| order.id))
            .filter(gone)
            .collect();
        for id in &over {
            self.remove_own(*id);
        }
        !over.is_empty()
    }

    /// The oldest in-flight entry on `side` the broker answered without a
    /// ticket, or whose answer was lost with the link, now known by the
    /// deal's order ticket. One sent and not answered yet has no deal: the
    /// bridge answers before it reads, so that deal is an older order's.
    /// A reply that carried no ticket must not leave its entry in flight
    /// forever. A deal that names its request is no other entry's.
    fn claim_unticketed_entry(
        &mut self,
        side: Side,
        ticket: u64,
        named: Option<&str>,
    ) -> Option<OrderId> {
        let loose = self.may_be_loose(side);
        let id = (self.entries.iter())
            .filter(|order| order.side == side && self.ids.ticket(order.id).is_none())
            .filter(|order| named.is_none_or(|tag| self.doubts.may_be_tagged(order.id, tag)))
            .find(|order| self.may_be_answered_by_deal(order.id, loose))?
            .id;
        self.forget_submit(id);
        self.ids.bind(id, ticket);
        Some(id)
    }

    /// An own order this session did not place — a previous session's, or
    /// one whose request's outcome was lost — gets an id and is shown.
    fn adopt(&mut self, ticket: u64) -> OrderId {
        let id = OrderId(self.next_order);
        self.next_order = self.next_order.saturating_add(1);
        self.ids.bind(id, ticket);
        self.ids.adopted.insert(ticket);
        id
    }

    /// Own orders and closes the broker holds no more, how they ended unknown.
    fn unlisted(&self, listed: &[OrderLine]) -> Vec<ClosedOrderLine> {
        let own = self.working.iter().chain(&self.entries);
        let own = own.filter_map(|order| self.ids.ticket(order.id));
        let closes = self.closing.iter().filter(|(_, close)| !close.filled);
        let own = own.chain(closes.map(|(ticket, _)| *ticket));
        let gone = own.filter(|&ticket| listed.iter().all(|line| line.ticket != ticket));
        let ended = |ticket| ClosedOrderLine {
            ticket,
            state: "unknown".to_owned(),
        };
        gone.map(ended).collect()
    }

    pub(super) fn apply_closed_orders(
        &mut self,
        lines: &[ClosedOrderLine],
        events: &mut Vec<VenueEvent>,
    ) {
        for line in lines {
            match line.state.as_str() {
                "started" | "placed" => continue,
                // A filled order is answered by its deals; a close is done
                // taking anything off, whatever its deals still say.
                "filled" => {
                    if let Some(close) = self.closing.get_mut(&line.ticket) {
                        close.filled = true;
                    }
                    continue;
                }
                _ => {}
            }
            if let Some(Closing { left: unfilled, .. }) = self.closing.remove(&line.ticket) {
                // A close the broker accepted and then dropped, in whole or
                // in part: that much of the position is still open, and the
                // trader has to know.
                let unfilled = if is_whole(unfilled) {
                    "some of it".to_owned()
                } else {
                    unfilled.normalize().to_string()
                };
                let ended = RejectReason::Venue {
                    code: None,
                    message: VenueText::new(&format!(
                        "close order {} ended {} with {unfilled} unfilled",
                        line.ticket, line.state,
                    )),
                    request: Some(VenueRequest::Close),
                };
                self.keep_unsent(self.view_key(), ended.to_string(), self.flattens);
                events.push(VenueEvent::Rejected(ended));
                continue;
            }
            let Some(id) = self.ids.order(line.ticket) else {
                continue;
            };
            if let Some(order) = self.remove_own(id) {
                self.note_cancelled(&order);
                self.cancel_on_ack.remove(&id);
                events.push(VenueEvent::Cancelled {
                    order,
                    reason: CancelReason::Venue,
                });
            }
        }
    }

    /// Book new deals against the position the deals made. The snapshot may
    /// show another one already, or not yet; it is applied after them.
    fn apply_deals(&mut self, news: &[&DealLine], events: &mut Vec<VenueEvent>) {
        if news.is_empty() {
            return;
        }
        let unknown = self.position_unknown();
        let (shown, made) = (self.book.take_position(), self.recon.made.take());
        let agree = matches!((&shown, &made), (Some(shown), Some(made)) if shown.side == made.side);
        let mut last = Shown {
            dropped: shown.is_none() && !unknown,
            position: shown,
        };
        self.book.set_position(match (&last.position, made) {
            // Its prices seen and its protection are the snapshot's.
            (Some(shown), Some(made)) if agree => Some(Position {
                quantity: made.quantity,
                avg_price: made.avg_price,
                ..shown.clone()
            }),
            (_, made) => made,
        });
        for deal in news {
            self.apply_deal(deal, &mut last, events);
        }
        self.recon.made = self.book.position().cloned();
        if !agree && last.position.is_some() {
            self.book.set_position(last.position);
        }
    }

    fn apply_deal(&mut self, deal: &DealLine, last: &mut Shown, events: &mut Vec<VenueEvent>) {
        let (Some(side), Some(quantity), Some(price)) = (
            wire::side(&deal.side),
            wire::decimal(&deal.volume),
            wire::decimal(&deal.price),
        ) else {
            return;
        };
        let is_close = self.close_tickets.contains(&deal.order);
        // Before the deal is taken off what follows its close.
        let was_unclear = self.is_unclear_close(deal);
        *self.recon.filled.entry(deal.order).or_default() += quantity;
        if let Some(Closing { left, .. }) = self.closing.get_mut(&deal.order) {
            // Only what this deal filled stops closing: the rest of a
            // partly filled close still works at the exchange.
            *left = left.saturating_sub(quantity);
            if *left <= Decimal::ZERO {
                self.closing.remove(&deal.order);
            }
        }
        let request = self.named_by(deal);
        let is_own_close = is_close || self.is_sent_close(deal);
        let mut order = self.ids.order(deal.order);
        if order.is_none()
            && !is_close
            && deal.magic == self.config.magic
            && !(deal.comment.as_deref()).is_some_and(|tag| self.doubts.is_doubted(tag))
        {
            let named = deal.comment.as_deref().filter(|_| request.is_some());
            order = self.claim_unticketed_entry(side, deal.order, named);
        }
        let ours = deal.magic == self.config.magic
            || order.is_some()
            || is_close
            || self.position_ticket == Some(deal.position_id);
        // A close of an own position the snapshot already dropped may carry no
        // magic: a terminal close, a stop or a target.
        if !ours && !self.recon.held.contains_key(&deal.position_id) {
            return;
        }
        if order.is_none() && !is_close && deal.reason == "expert" {
            self.fill_unticketed(
                request.or(self.sent_close(deal)),
                side,
                quantity,
                deal.ticket,
            );
            self.count_nameless(deal, side, quantity);
        }
        let (role, exit) = match deal.reason.as_str() {
            "sl" => (FillRole::StopLoss, ExitReason::StopLoss),
            "tp" => (FillRole::TakeProfit, ExitReason::TakeProfit),
            _ if is_close => (FillRole::Close, ExitReason::Manual),
            _ if !ours => (FillRole::Close, ExitReason::Manual),
            _ => match order {
                Some(id) => (FillRole::Entry(id), ExitReason::Reversal),
                None if deal.entry == "in" => (
                    FillRole::Entry(self.adopt(deal.order)),
                    ExitReason::Reversal,
                ),
                // An own close this side never sent, while latched: the
                // bridge's kill-switch sweep.
                None if self.sweeps_here() && deal.magic == self.config.magic => {
                    (FillRole::Close, ExitReason::KillSwitch)
                }
                None => (FillRole::Close, ExitReason::Manual),
            },
        };
        let fill = Fill {
            timestamp_ms: self.mark.ms,
            agg_id: self.mark.agg_id,
            side,
            price,
            quantity,
            role,
        };
        if ours {
            events.push(VenueEvent::Filled(fill));
        }
        self.recon.booked += signed(side, quantity);
        // Of the order a position is named after, not one that adds to it, and
        // no part of its fill was read as history.
        let sent = order.is_some_and(|id| self.ids.sent.contains(&id));
        let whole = sent || !self.deals.before.contains(&deal.order);
        if whole && deal.entry == "in" && deal.order == deal.position_id {
            self.recon.proof.opens();
        }
        // Sent from here or listed before: not one that a hand opens with now.
        let known = order.is_some_and(|id| self.ids.left.contains_key(&id));
        let own = !is_own_close && (known || request.is_some());
        self.prove(signed(side, quantity), deal.order, own);
        if let FillRole::Entry(id) = role {
            self.consume_entry(id, quantity);
        }
        if matches!(deal.entry.as_str(), "in" | "inout") {
            // Its exit may come before any snapshot lists the position.
            self.recon.held.entry(deal.position_id).or_insert(price);
        }
        if deal.entry == "in" {
            self.position_ticket.get_or_insert(deal.position_id);
        }
        // More than the deals made closes: a deal of it never came. The
        // position shown is then the better witness.
        let open_against = |open: Option<&Position>| {
            open.filter(|open| open.side != side)
                .map_or(Decimal::ZERO, |open| open.quantity)
        };
        let made = open_against(self.book.position());
        let short = match deal.entry.as_str() {
            "in" => false,
            "inout" => made.is_zero(),
            _ => made < quantity,
        };
        if short && open_against(last.position.as_ref()) > made {
            self.book.set_position(last.position.take());
        }
        // What neither knows counts from the price it was last seen at.
        let rest = if is_plain_close(deal) {
            (quantity - open_against(self.book.position())).max(Decimal::ZERO)
        } else {
            Decimal::ZERO
        };
        if rest > Decimal::ZERO && self.deals.unbased {
            // Of a position never read: closed, at a result nobody knows.
            events.push(unattributed(deal, side, rest, price, None));
        } else if rest > Decimal::ZERO
            && let Some(open) = self.entry_price(deal)
        {
            let points = signed_points(side.opposite(), open, price, rest);
            events.push(unattributed(deal, side, rest, price, Some(points)));
        } else if rest > Decimal::ZERO {
            events.extend(self.note_unpriced(deal, is_own_close));
        }
        if rest >= quantity {
            return;
        }
        let was_open = self.book.position().is_some();
        let booked = Fill {
            quantity: quantity - rest,
            ..fill
        };
        let trade = self.book.fill(&booked, exit, None);
        let opened = self.book.position().is_some_and(|open| open.side == side);
        let turned = opened && (trade.is_some() || !was_open);
        match trade {
            // A snapshot already dropped the position this deal closes: no
            // round trip was shown to end, but its points count.
            Some(trade) if !ours || last.dropped => {
                let points = Some(trade.pnl_points);
                events.push(unattributed(deal, side, trade.quantity, price, points));
            }
            Some(trade) => {
                let mode = self
                    .account
                    .as_ref()
                    .map_or(quantick_trading::TradeMode::Unknown, |facts| {
                        facts.trade_mode
                    });
                events.push(VenueEvent::Closed {
                    trade,
                    broker_account: Some(mode),
                });
            }
            None if !ours => events.push(unattributed(deal, side, quantity, price, None)),
            None => {}
        }
        if turned {
            last.dropped = false;
        }
        // A close that leaves its own side open turned the position, or added to
        // one already turned.
        if opened
            && is_own_close
            && let Some(open) = self.book.position()
        {
            let quantity = open.quantity;
            events.push(VenueEvent::Notice(VenueNotice::CloseTurned {
                side,
                quantity,
            }));
            // A flatten still waiting would correct it; that is the hand's to ask.
            let waits =
                |exit: &super::exit::WaitingExit| exit.by_hand && (exit.unclear || was_unclear);
            if self.exit.as_ref().is_some_and(waits) {
                self.drop_exit(events);
            }
        }
        if self.book.position().is_none() {
            self.position_ticket = None;
        }
    }

    /// Take a fill off the entry it answers; a fully filled entry stops
    /// working and stops being in flight. For one of an earlier session only
    /// the broker's list says that ([`Self::drop_filled`]).
    fn consume_entry(&mut self, id: OrderId, quantity: Decimal) {
        let mut sent = self.working.iter_mut().chain(self.entries.iter_mut());
        let Some(order) = sent.find(|order| order.id == id) else {
            return;
        };
        let left = self.ids.left.entry(id).or_insert(order.quantity);
        *left = left.saturating_sub(quantity);
        order.quantity = order.quantity.min(*left);
        if *left <= Decimal::ZERO && self.ids.sent.contains(&id) {
            self.remove_own(id);
        }
    }
}

/// The position the last snapshot showed, while the deals of the next are
/// booked.
struct Shown {
    position: Option<Position>,
    /// It no longer listed the position those deals close.
    dropped: bool,
}

fn is_plain_close(deal: &DealLine) -> bool {
    matches!(deal.entry.as_str(), "out" | "out_by")
}

/// The close of an own position no longer shown, and what it made if known.
fn unattributed(
    deal: &DealLine,
    side: Side,
    volume: Decimal,
    price: Decimal,
    pnl_points: Option<Decimal>,
) -> VenueEvent {
    VenueEvent::Notice(VenueNotice::UnattributedClose {
        side,
        volume,
        price,
        reason: deal.reason.replace(char::is_control, " "),
        pnl_points,
    })
}

/// Why the terminal, or the bridge before it, refused `request`, in its words,
/// or that its answer does not say ([`unsure`]).
pub(super) fn refusal(reply: &Reply, request: Option<VenueRequest>) -> RejectReason {
    if reply.code.as_deref() == Some(wire::KILL_HALTED) {
        // A close is refused only beside the sweep's own.
        if request == Some(VenueRequest::Close) {
            return RejectReason::KillCloses;
        }
        return RejectReason::KillHalted;
    }
    let words = reply.comment.as_deref().or(reply.error.as_deref());
    let (code, message) = (reply.retcode, VenueText::new(words.unwrap_or_default()));
    match request {
        Some(request) if unsure(reply) => RejectReason::Unclear {
            code,
            message,
            request,
        },
        _ => RejectReason::Venue {
            code,
            message,
            request,
        },
    }
}

fn account_text(account: &HaltedAccount) -> String {
    format!("{} at {}", account.login, account.server)
}

fn broker_order(
    id: OrderId,
    side: Side,
    kind: EntryKind,
    price: Decimal,
    quantity: Decimal,
    bracket: Bracket,
    placed_ms: i64,
) -> Order {
    Order {
        id,
        side,
        kind,
        price: Some(price),
        quantity,
        bracket,
        cancel_at: None,
        flat_only: false,
        placed_ms,
        role: OrderRole::Entry,
        oco: None,
        reduce_only: false,
        origin: None,
    }
}
