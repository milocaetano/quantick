//! The real MetaTrader venue over [`super::exchange`], and the presses.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use quantick_broker_mt5::fake::FakeBridge;
use quantick_broker_mt5::{BrokerConfig, Mt5Venue};
use quantick_engine::Side;
use quantick_trading::reconcile::Mismatch;
use quantick_trading::{
    BrokerVenue, CloseAmount, OrderIntent, RejectReason, TradingVenue, VenueEvent, VenueNotice,
    VenueRequest,
};
use rust_decimal::Decimal;

use super::exchange::{Comments, Exchange, MAGIC, SYMBOL};

const START: i64 = 1_800_000_000_000;

fn venue_config(tag: &str) -> BrokerConfig {
    BrokerConfig {
        symbol: SYMBOL.into(),
        magic: MAGIC,
        deviation_points: 10,
        session_tag: tag.into(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exit {
    Close,
    Flatten,
}

/// As long as the app makes it.
const TAG: &str = "q12345-1766570000000";

pub struct Desk {
    pub venue: Mt5Venue,
    pub exchange: Exchange,
    pub now: i64,
    pub said: Vec<VenueEvent>,
}

impl Desk {
    pub fn new(net: i64) -> Self {
        let desk = Self::over(net, None);
        assert_eq!(desk.shown(), net);
        desk
    }

    /// The own position line does not read from the first state on.
    pub fn garbled(net: i64, garbled: (&'static str, serde_json::Value)) -> Self {
        Self::over(net, Some(garbled))
    }

    fn over(net: i64, garbled: Option<(&'static str, serde_json::Value)>) -> Self {
        let (link, bridge) = FakeBridge::new();
        let venue = Mt5Venue::new(venue_config(TAG), Box::new(link));
        bridge.connect("bridge-1");
        let mut desk = Self {
            venue,
            exchange: Exchange::new(bridge, net, "demo"),
            now: START,
            said: Vec::new(),
        };
        desk.exchange.garbled = garbled;
        desk.poll();
        for _ in 0..3 {
            desk.pump(100);
        }
        assert!(desk.venue.core().write_block().is_none(), "ready to trade");
        desk
    }

    /// At a broker that keeps the comment of each order.
    pub fn commented(net: i64) -> Self {
        let mut desk = Self::new(net);
        desk.exchange.comments = Comments::Kept;
        desk
    }

    pub fn poll(&mut self) {
        self.exchange.now = self.now;
        let events = BrokerVenue::poll(&mut self.venue);
        self.said.extend(events);
        let events = BrokerVenue::tick(&mut self.venue, self.now);
        self.said.extend(events);
    }

    /// A state read while something happened in the middle of it.
    pub fn torn(&mut self, read: impl FnOnce(&mut Exchange)) {
        self.now += 100;
        self.exchange.now = self.now;
        self.exchange.withhold = false;
        read(&mut self.exchange);
        self.poll();
    }

    /// Answers, a fill of the newest order and the state, all in one read.
    pub fn swift(&mut self, most: i64) {
        self.now += 100;
        self.exchange.now = self.now;
        self.exchange.accept();
        if let Some(newest) = self.exchange.queue.len().checked_sub(1) {
            self.exchange.fill(newest, most);
        }
        self.exchange.state();
        self.poll();
    }

    /// `ms` later the bridge answers what was sent and says its state.
    pub fn pump(&mut self, ms: i64) {
        self.now += ms;
        self.exchange.now = self.now;
        self.exchange.accept();
        self.exchange.state();
        self.poll();
    }

    /// Long enough for every order, late one and give-up to be over.
    pub fn settle(&mut self) {
        for _ in 0..24 {
            self.pump(900);
            self.exchange.fill_all();
        }
        self.pump(900);
    }

    /// With nothing on its way, a crossed close has no excuse any more.
    pub fn before_press(&mut self) {
        if self.venue.in_flight() == 0 && self.exchange.quiet() {
            self.exchange.excused = false;
        }
    }

    pub fn order(&mut self, signed: i64) {
        self.before_press();
        // A new order beside a close already sent can cross it: he asked.
        if self.venue.in_flight() > 0 || self.exchange.close_pending() {
            self.exchange.excused = true;
        }
        let side = if signed > 0 { Side::Buy } else { Side::Sell };
        let intent = OrderIntent::market(side, Decimal::from(signed.abs()));
        let events = self.venue.submit(intent);
        self.said.extend(events);
    }

    pub fn limit(&mut self, signed: i64) {
        // It may fill beside any close, whenever it likes.
        self.exchange.excused = true;
        let side = if signed > 0 { Side::Buy } else { Side::Sell };
        let size = Decimal::from(signed.abs());
        let events = self
            .venue
            .submit(OrderIntent::limit(side, size, Decimal::from(10_000)));
        self.said.extend(events);
    }

    pub fn exit(&mut self, exit: Exit) {
        self.before_press();
        let events = match exit {
            Exit::Close => self.venue.close(CloseAmount::All),
            Exit::Flatten => self.venue.flatten(),
        };
        self.said.extend(events);
    }

    /// The trader acknowledges what the panel shows.
    pub fn ack(&mut self) -> Result<(), &'static str> {
        let report = self.venue.reconcile();
        if report.unacked().any(Mismatch::is_doubt) {
            BrokerVenue::ack_doubts(&mut self.venue, report.revision)?;
        }
        let report = self.venue.reconcile();
        if report.unacked().next().is_some() {
            BrokerVenue::ack_reconcile(&mut self.venue, report.revision)?;
        }
        Ok(())
    }

    pub fn doubts(&self) -> usize {
        self.venue.reconcile().unacked().count()
    }

    pub fn part(&mut self, quantity: i64) {
        self.before_press();
        let events = self
            .venue
            .close(CloseAmount::Partial(Decimal::from(quantity)));
        self.said.extend(events);
    }

    pub fn shown(&self) -> i64 {
        self.venue.position().map_or(0, |open| {
            let quantity: i64 = open.quantity.normalize().to_string().parse().unwrap();
            if open.side == Side::Buy {
                quantity
            } else {
                -quantity
            }
        })
    }

    /// Limits resting at the broker beyond those the app lists.
    pub fn forgotten_orders(&self) -> usize {
        let queue = self.exchange.queue.iter();
        let resting = queue.filter(|order| order.kind == "limit").count();
        resting.saturating_sub(self.venue.working_orders().len())
    }

    pub fn log(&self) -> String {
        self.exchange.log.join(", ")
    }

    /// The account is flat, the venue agrees and nothing is left waiting.
    pub fn flat(&self) -> Result<(), String> {
        let (net, shown, idle) = (self.exchange.net, self.shown(), self.venue.is_idle());
        if (net, shown, idle) == (0, 0, true) && self.exchange.crossed.is_empty() {
            return Ok(());
        }
        Err(format!(
            "ends {net}, shown {shown}, idle {idle}, crossed {:?}\n  did: {}\n  said: {:?}",
            self.exchange.crossed,
            self.log(),
            self.said
        ))
    }

    /// An outcome was called unknown.
    pub fn said_unknown(&self) -> bool {
        (self.said.iter()).any(|event| {
            matches!(
                event,
                VenueEvent::Notice(VenueNotice::OutcomeUnknown { .. })
            )
        })
    }

    /// A request was said never to have been sent.
    pub fn said_unsent(&self) -> bool {
        (self.said.iter())
            .any(|event| matches!(event, VenueEvent::Notice(VenueNotice::NotSent { .. })))
    }

    pub fn said_changing(&self) -> bool {
        (self.said).contains(&VenueEvent::Notice(VenueNotice::CloseWhileChanging))
    }

    /// The exit itself was said to be unfinished: its close was refused, not
    /// sent, dropped or not clearly answered, or its cancel never arrived. An entry's
    /// unclear answer says nothing about the exit.
    pub fn exit_said(&self) -> bool {
        let of_exit = |event: &VenueEvent| match event {
            VenueEvent::Notice(
                VenueNotice::OutcomeUnknown { request, .. } | VenueNotice::NotSent { request },
            )
            | VenueEvent::Rejected(RejectReason::Unclear { request, .. }) => {
                matches!(request, VenueRequest::Close | VenueRequest::Cancel)
            }
            VenueEvent::Notice(
                VenueNotice::ExitDropped
                | VenueNotice::ExitCut { .. }
                | VenueNotice::OtherAccount { exit: true, .. }
                | VenueNotice::CancelNotSent { .. },
            )
            | VenueEvent::Rejected(RejectReason::KillCloses) => true,
            _ => false,
        };
        self.close_refused() || self.said_changing() || self.said.iter().any(of_exit)
    }

    /// The broker refused a close.
    pub fn close_refused(&self) -> bool {
        (self.said.iter()).any(|event| {
            matches!(
                event,
                VenueEvent::Rejected(RejectReason::Venue {
                    request: Some(VenueRequest::Close),
                    ..
                })
            )
        })
    }

    pub fn show(&mut self, symbol: &str) {
        let events = BrokerVenue::set_symbol(&mut self.venue, symbol);
        self.said.extend(events);
        self.pump(100);
        self.pump(100);
    }

    /// The app starts again on the same day, everything read before it ended.
    pub fn restart(&mut self) {
        let (link, bridge) = FakeBridge::new();
        self.venue = Mt5Venue::new(venue_config("s2"), Box::new(link));
        bridge.connect("bridge-1");
        self.exchange.bridge = bridge;
        let _name = self.exchange.new_session(false);
        self.poll();
        for _ in 0..3 {
            self.pump(100);
        }
    }

    /// The points of every close told so far.
    pub fn counted(&self) -> Decimal {
        (self.said.iter())
            .filter_map(|event| match event {
                VenueEvent::Closed { trade, .. } => Some(trade.pnl_points),
                VenueEvent::Notice(VenueNotice::UnattributedClose { pnl_points, .. }) => {
                    *pnl_points
                }
                _ => None,
            })
            .sum()
    }

    /// The bridge's session breaks and comes back.
    pub fn drop_link(&mut self, executed: bool, filled: bool, same_process: bool) {
        self.exchange.mute = true;
        if executed {
            self.exchange.accept();
        }
        let _never_read = self.exchange.bridge.take_sent();
        self.exchange.bridge.disconnect();
        self.poll();
        if filled {
            self.exchange.fill_all();
        }
        self.now += 2_000;
        self.poll();
        let name = self.exchange.new_session(same_process);
        self.exchange.bridge.connect(&name);
        self.poll();
        self.pump(100);
    }

    /// The terminal holds the bridge for seven seconds inside one order.
    pub fn hang(&mut self, reached: usize) {
        self.exchange.accept_at_most(reached);
        for _ in 0..7 {
            self.now += 1_000;
            self.exchange.now = self.now;
            let events = BrokerVenue::tick(&mut self.venue, self.now);
            self.said.extend(events);
        }
        self.poll();
        self.pump(100);
    }
}
