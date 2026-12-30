//! Moving an order: the price of a resting limit, or the stop or the target of the set.
//!
//! One press sends one `order_amend` for each order it moves, and nothing here sends it
//! again. The order keeps its old price until a report shows the new one, and takes no
//! other change before that:
//!
//! ```text
//! Nothing ---- ok: false --------------------> over, at the old price
//! Nothing ---- ok: true ---------------------> Accepted
//! Nothing, Accepted -- 6 s, or session lost --> Silence: it may be at either price
//!
//! any, a report with the new price ----------> over, at the new price
//! Accepted, a report with a third price -----> over, at that one
//! Silence, the next report with a price -----> over, at that one
//! ```

use quantick_engine::Side;
use quantick_plugin_protocol::{HostToPluginMsg, RefusalReason};
use quantick_trading::reconcile::ORDER_IN_DOUBT;
use quantick_trading::{Bracket, OrderId, RejectReason, VenueEvent, VenueNotice, VenueRequest};
use rust_decimal::Decimal;

use super::exit::FLATTEN_RUNS;
use super::orders::{Stage, Tracked};
use super::{LINK_DOWN, NO_PAIR, NO_STATE, NOT_VALID, PluginCore, STOP_TRIGGERED, refusal, waited};

pub const CHANGE_PENDING: &str =
    "the broker has not answered the last change to this order yet - wait for it";
pub const NOT_CONFIRMED: &str =
    "the broker has not confirmed this order yet - wait for it, then change it";

/// What the plugin said of a change so far.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Heard {
    Nothing,
    Accepted,
    /// For too long.
    Silence,
}

/// A change of an order's price that no report has settled.
#[derive(Debug, Clone, Copy)]
pub(super) struct Change {
    request: u64,
    /// When it was sent, or accepted.
    since_ms: i64,
    from: Option<Decimal>,
    to: Decimal,
    heard: Heard,
}

impl Change {
    fn is_settled_by(&self, shown: Option<Decimal>) -> bool {
        shown == Some(self.to)
            || match self.heard {
                Heard::Nothing => false,
                Heard::Accepted => shown != self.from,
                Heard::Silence => true,
            }
    }
}

fn kind_of(one: &Tracked) -> VenueRequest {
    if one.is_protective() {
        VenueRequest::Stops
    } else {
        VenueRequest::Modify
    }
}

impl PluginCore {
    // --- pressed ----------------------------------------------------------

    /// Move the resting limit order `id` to the price step nearest to `price`, its
    /// quantity as it is.
    pub fn amend_price(&mut self, id: OrderId, price: Decimal) -> Vec<VenueEvent> {
        if price <= Decimal::ZERO {
            return vec![VenueEvent::Rejected(RejectReason::PriceNotPositive)];
        }
        let price = self.nearest_step(price);
        let wanted = |one: &&Tracked| one.id() == id && one.is_resting_limit();
        let Some(one) = self.shown().find(wanted) else {
            return vec![VenueEvent::Rejected(RejectReason::UnknownOrder(id))];
        };
        let stays = one.price() == Some(price);
        if let Some(sentence) = self.order_block(one).or_else(|| self.change_block()) {
            return Self::blocked(sentence);
        }
        if stays {
            return Vec::new();
        }
        if self.halted() {
            return vec![VenueEvent::Rejected(RejectReason::KillHalted)];
        }
        self.send_changes(&[(id, price)])
    }

    /// Move the orders of the set here to the levels of `bracket`, each that has
    /// another one; cancel the one it leaves out, and send alone the one it adds. `None`
    /// where the orders here are not one of each at most, or it has parts.
    pub(super) fn change_set(&mut self, side: Side, bracket: &Bracket) -> Option<Vec<VenueEvent>> {
        let open = self.book.position()?;
        let shown = |stops: bool| {
            if stops {
                open.stop_loss
            } else {
                open.take_profit
            }
        };
        if bracket.is_laddered() {
            return None;
        }
        let (mut set, mut added, mut removed) = (Vec::new(), None, Vec::new());
        for (stops, level) in [(true, bracket.stop_loss()), (false, bracket.take_profit())] {
            let its = self.set_here().filter(|one| one.is_stop() == stops);
            match (its.collect::<Vec<_>>().as_slice(), level) {
                ([], None) => {}
                // Nobody took away an order the chart does not show.
                (_, None) if shown(stops).is_none() => {}
                ([one], Some(level)) if one.side() != side => set.push((*one, level)),
                ([one], None) if one.side() != side => removed.push(*one),
                ([], Some(level)) => added = Some((stops, level)),
                _ => return None,
            }
        }
        if set.is_empty() && removed.is_empty() {
            return None;
        }
        let moved: Vec<_> = (set.iter())
            .filter(|(one, level)| one.price() != Some(*level))
            .collect();
        if moved.is_empty() && added.is_none() && removed.is_empty() {
            let waits = set.iter().any(|(one, _)| one.change.is_some());
            return Some(if waits {
                Self::blocked(CHANGE_PENDING)
            } else {
                Vec::new()
            });
        }
        if let Some(sentence) = moved.iter().find_map(|(one, _)| self.order_block(one)) {
            return Some(Self::blocked(sentence));
        }
        let mut here = set
            .iter()
            .map(|(one, _)| *one)
            .chain(removed.iter().copied());
        let ends = |one: &Tracked| one.cancelled && !one.cancel_failed;
        if (added.is_some() || !removed.is_empty()) && here.clone().any(ends) {
            return Some(Self::blocked(CHANGE_PENDING));
        }
        let stop = here.find(|one| one.is_stop());
        if let Some((false, _)) = added {
            // Only a stop the broker holds gets a target beside it.
            let waits = stop.and_then(|one| self.order_block(one));
            let block = waits.or((!self.links_exits()).then_some(NO_PAIR));
            if let Some(sentence) = block {
                return Some(Self::blocked(sentence));
            }
        }
        if self.halted() && bracket.loosens_stop(side, stop.and_then(Tracked::price)) {
            return Some(vec![VenueEvent::Rejected(RejectReason::KillHalted)]);
        }
        // An order that stays is no reason to refuse the other one.
        let level = |stops: bool| {
            let its = moved.iter().find(|(one, _)| one.is_stop() == stops);
            let new = added.filter(|(its, _)| *its == stops);
            its.map(|(_, level)| *level).or(new.map(|(_, level)| level))
        };
        if let Some(reason) = self.levels_block(side, false, level(true), level(false)) {
            return Some(vec![VenueEvent::Rejected(reason)]);
        }
        let moves: Vec<_> = (moved.iter())
            .map(|(one, level)| (one.id(), *level))
            .collect();
        let removed: Vec<_> = (removed.iter())
            .map(|one| (one.id(), one.is_stop()))
            .collect();
        let mut events = self.send_changes(&moves);
        if let Some((stops, level)) = added.filter(|_| events.is_empty()) {
            events = self.add_to_set(stops, level);
        }
        for (id, stops) in removed {
            if events.is_empty() {
                events = self.cancel(id);
            }
            if events.is_empty() {
                self.want_no_more(stops);
            }
        }
        Some(events)
    }

    /// Why no order here can be moved now.
    fn change_block(&self) -> Option<&'static str> {
        if !self.reached() || self.exit_account().is_err() {
            Some(LINK_DOWN)
        } else if !self.is_read() {
            Some(NO_STATE)
        } else if self.a_flatten_is_open() {
            Some(FLATTEN_RUNS)
        } else {
            self.account_block()
        }
    }

    /// Why this one cannot.
    pub(super) fn order_block(&self, one: &Tracked) -> Option<&'static str> {
        let ends = self.cancels.values().any(|(id, _)| *id == one.id());
        if one.change.is_some() || ends {
            Some(CHANGE_PENDING)
        } else if one.stage() == Stage::InDoubt {
            Some(ORDER_IN_DOUBT)
        } else if one.stage() != Stage::Working {
            Some(NOT_CONFIRMED)
        } else {
            one.triggered.then_some(STOP_TRIGGERED)
        }
    }

    /// The only place an `order_amend` is built. All of `moves` leave, or none.
    pub(super) fn send_changes(&mut self, moves: &[(OrderId, Decimal)]) -> Vec<VenueEvent> {
        let mut ready = Vec::new();
        for (id, to) in moves {
            match self.change(*id, *to) {
                Ok(change) => ready.push((*id, change)),
                Err(sentence) => return Self::blocked(sentence),
            }
        }
        for (id, (change, message)) in ready {
            if let Some(one) = self.orders.get_mut(&id) {
                one.change = Some(change);
                self.push(message);
            }
        }
        Vec::new()
    }

    fn change(
        &mut self,
        id: OrderId,
        to: Decimal,
    ) -> Result<(Change, HostToPluginMsg), &'static str> {
        let (account, since_ms) = self.exit_account().map_err(|_| LINK_DOWN)?;
        let request = self.take_request(since_ms);
        let one = self.orders.get(&id).ok_or(NOT_VALID)?;
        let stops = one.is_stop();
        let message = HostToPluginMsg::OrderAmend {
            account,
            request,
            id: one.tag().clone(),
            price: (!stops).then_some(to),
            stop_price: stops.then_some(to),
            stop_limit: if stops {
                self.limit_of(one.side().opposite(), to)?
            } else {
                None
            },
        };
        let execution = self.session.as_ref().map(|said| &said.execution);
        if message.validate(execution.ok_or(LINK_DOWN)?).is_err() {
            return Err(NOT_VALID);
        }
        let change = Change {
            request,
            since_ms,
            from: one.price(),
            to,
            heard: Heard::Nothing,
        };
        Ok((change, message))
    }

    // --- followed ---------------------------------------------------------

    /// Whether `request` was a change, and then its answer: `refused` with the plugin's
    /// reason and words, or accepted.
    pub(super) fn on_change_result(
        &mut self,
        request: u64,
        refused: Option<(Option<RefusalReason>, Option<&str>)>,
        events: &mut Vec<VenueEvent>,
    ) -> bool {
        let asked = |one: &&mut Tracked| one.change.is_some_and(|it| it.request == request);
        let Some(one) = self.orders.values_mut().find(asked) else {
            return false;
        };
        let (id, kind) = (one.id(), kind_of(one));
        if let Some((reason, text)) = refused {
            one.change = None;
            events.push(refusal(reason, text, kind));
            return true;
        }
        // After the silence was said, only a report settles it.
        let waits = (one.change.as_mut()).filter(|change| change.heard == Heard::Nothing);
        if let Some(change) = waits {
            change.heard = Heard::Accepted;
            change.since_ms = self.clock.unwrap_or(change.since_ms);
            let to = change.to;
            self.want_level(id, to);
            self.settle_change(id, events);
        }
        true
    }

    /// The order `id` ended, or a report gave its price.
    pub(super) fn settle_change(&mut self, id: OrderId, events: &mut Vec<VenueEvent>) {
        let Some(one) = self.orders.get_mut(&id) else {
            return;
        };
        let (shown, ended) = (one.price(), one.stage() == Stage::Ended);
        let settles = |change: &mut Change| ended || change.is_settled_by(shown);
        let settled = one.change.take_if(settles);
        let (Some(change), Some(price)) = (settled, shown) else {
            return;
        };
        let moved = shown != change.from;
        if one.is_protective() {
            // An old price in its last report undoes no change that was accepted.
            if moved || !ended {
                self.want_level(id, price);
            }
        } else if moved && !ended {
            events.push(VenueEvent::Updated(one.left()));
        }
    }

    /// Say once of each change that waited [`super::WAIT_MS`] at `now_ms`, or of all,
    /// that nobody knows what became of it.
    pub(super) fn doubt_changes(&mut self, now_ms: Option<i64>, events: &mut Vec<VenueEvent>) {
        for one in self.orders.values_mut() {
            let (id, request) = (one.id(), kind_of(one));
            let over = |change: &&mut Change| {
                change.heard != Heard::Silence
                    && now_ms.is_none_or(|now_ms| waited(change.since_ms, now_ms))
            };
            if let Some(change) = one.change.as_mut().filter(over) {
                change.heard = Heard::Silence;
                events.push(VenueEvent::Notice(VenueNotice::OutcomeUnknown {
                    request,
                    id: Some(id),
                }));
            }
        }
    }

    /// The price asked for `one` that the broker did not confirm yet. Once the silence
    /// was said there is none.
    fn wanted(one: &Tracked) -> Option<Decimal> {
        let waits = one.change.filter(|change| change.heard != Heard::Silence);
        waits.map(|change| change.to)
    }

    #[must_use]
    pub fn wanted_price(&self, id: OrderId) -> Option<Decimal> {
        self.orders.get(&id).and_then(Self::wanted)
    }

    /// The stop and the target on their way: new, or to another price.
    #[must_use]
    pub fn wanted_levels(&self) -> Bracket {
        let level = |stops: bool| {
            let mut its = self.set_here().filter(|one| one.is_stop() == stops);
            its.find_map(|one| match one.stage() {
                Stage::OnItsWay { .. } | Stage::Queued => one.price(),
                _ => Self::wanted(one),
            })
        };
        Bracket::whole(level(true), level(false))
    }

    /// Whether a change here only lacks a report of the order.
    pub(super) fn wants_a_price(&self) -> bool {
        let lacks = |one: &Tracked| one.change.is_some_and(|it| it.heard != Heard::Nothing);
        self.shown().any(lacks)
    }
}
