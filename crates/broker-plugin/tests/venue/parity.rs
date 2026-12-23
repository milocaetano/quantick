//! The plugin venue and the fake venue, through the same port calls. The
//! bracket step of the shared lifecycle is left out: this venue refuses one.

use quantick_engine::Side;
use quantick_plugin_protocol::{HostToPluginMsg, OrderKind, OrderPlace, OrderStatus};
use quantick_trading::fake::{FakeVenue, print_at};
use quantick_trading::{CloseAmount, OrderIntent, TradingVenue, VenueEvent};

use crate::rig::{PRICE, Rig, dec, report};

/// One venue under test and how its market answers.
trait Market {
    fn venue(&mut self) -> &mut dyn TradingVenue;
    fn answer(&mut self, price: i64);
}

impl Market for FakeVenue {
    fn venue(&mut self) -> &mut dyn TradingVenue {
        self
    }

    fn answer(&mut self, price: i64) {
        self.on_trade(&print_at(0, dec(price), 1));
    }
}

/// A broker behind the plugin: market orders fill, the rest does as told.
struct Broker {
    rig: Rig,
    resting: Option<OrderPlace>,
    net: i64,
}

impl Market for Broker {
    fn venue(&mut self) -> &mut dyn TradingVenue {
        &mut self.rig.venue
    }

    fn answer(&mut self, price: i64) {
        for message in self.rig.sent() {
            match message {
                HostToPluginMsg::OrderPlace(sent) if sent.kind == OrderKind::Market => {
                    let size = i64::try_from(sent.quantity).unwrap();
                    self.net += match sent.side {
                        quantick_plugin_protocol::OrderSide::Buy => size,
                        quantick_plugin_protocol::OrderSide::Sell => -size,
                    };
                    self.rig
                        .order(report(&sent, OrderStatus::Filled, size, price));
                    self.rig.moved_to(self.net);
                }
                HostToPluginMsg::OrderPlace(sent) => {
                    self.rig.order(report(&sent, OrderStatus::Working, 0, 0));
                    self.resting = Some(sent);
                }
                HostToPluginMsg::OrderAmend { request, .. } => {
                    self.rig.result(request, true);
                }
                HostToPluginMsg::OrderCancel { request, .. } => {
                    let gone = self.resting.take().expect("a resting order");
                    self.rig.order(report(&gone, OrderStatus::Cancelled, 0, 0));
                    self.rig.result(request, true);
                }
                _ => {}
            }
        }
    }
}

fn both() -> [(&'static str, Box<dyn Market>); 2] {
    let mut fake = FakeVenue::new();
    fake.seed(&print_at(0, dec(PRICE), 0));
    let broker = Broker {
        rig: Rig::ready(),
        resting: None,
        net: 0,
    };
    [
        ("fake venue", Box::new(fake)),
        ("plugin venue", Box::new(broker)),
    ]
}

#[test]
fn a_working_orders_life_is_the_same_on_both_venues() {
    for (name, mut market) in both() {
        let intent = OrderIntent::limit(Side::Buy, dec(2), dec(PRICE - 100));
        let events = market.venue().submit(intent);
        assert!(matches!(events[..], [VenueEvent::Placed(_)]), "{name}");
        market.answer(PRICE);
        let id = market.venue().working_orders()[0].id;
        assert!(!market.venue().is_idle(), "{name}");

        market.venue().amend_price(id, dec(PRICE - 50));
        market.answer(PRICE);
        let moved = market.venue().working_order(id).and_then(|o| o.price);
        assert_eq!(moved, Some(dec(PRICE - 50)), "{name}");

        market.venue().cancel(id);
        market.answer(PRICE);
        assert!(market.venue().is_idle(), "{name}");
    }
}

#[test]
fn entries_and_closes_book_the_same_round_trip_on_both_venues() {
    for (name, mut market) in both() {
        let nothing = market.venue().close(CloseAmount::All);
        assert!(matches!(nothing[..], [VenueEvent::Rejected(_)]), "{name}");

        market
            .venue()
            .submit(OrderIntent::market(Side::Buy, dec(2)));
        assert_eq!(market.venue().in_flight(), 1, "{name}");
        assert!(market.venue().position().is_none(), "{name}");
        market.answer(PRICE);
        assert_eq!(market.venue().in_flight(), 0, "{name}");

        market.venue().seed(&print_at(0, dec(PRICE + 10), 2));
        market.venue().close(CloseAmount::Partial(dec(1)));
        market.answer(PRICE + 10);
        let open = market.venue().position().map(|open| open.quantity);
        assert_eq!(open, Some(dec(1)), "{name}: never reverses");
        assert_eq!(market.venue().closed_trades().len(), 1, "{name}");
        assert_eq!(market.venue().realized_points(), dec(10), "{name}");
    }
}
