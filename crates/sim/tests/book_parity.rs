//! Position bookkeeping, pinned: one scripted run of fills through the
//! simulator and through the fake venue, each recorded step by step (events,
//! position, round trips, realized points) against a golden transcript.
//!
//! The script covers what netting does: open, average in, partial close, a
//! reduction that keeps part of the position, a reversal through zero, an
//! exact reversal to flat, a protective exit and a reset, long and short,
//! with a commission and an origin set. The transcripts are what each venue
//! did before their bookkeeping was shared, so they must not change.

use std::fmt::Write as _;

use quantick_engine::{Side, Trade};
use quantick_sim::Simulator;
use quantick_trading::fake::FakeVenue;
use quantick_trading::{
    Bracket, CloseAmount, Commission, FillCosts, OrderIntent, TradeOrigin, TradingVenue, VenueEvent,
};
use rust_decimal::Decimal;

fn dec(value: i64) -> Decimal {
    Decimal::from(value)
}

/// A print: the id doubles as a readable timestamp (`ts = id * 1000`).
fn print(agg_id: u64, price: i64) -> Trade {
    Trade {
        agg_id,
        timestamp_ms: i64::try_from(agg_id).expect("test ids are small") * 1000,
        price: dec(price),
        quantity: Decimal::ONE,
        side: Side::Buy,
    }
}

fn market(side: Side, quantity: i64, stop: Option<i64>, take: Option<i64>) -> OrderIntent {
    OrderIntent::market(side, dec(quantity))
        .with_bracket(Bracket::whole(stop.map(dec), take.map(dec)))
}

/// The run, step by step, as text.
struct Transcript<'a> {
    venue: &'a mut dyn TradingVenue,
    text: String,
    seen_closed: usize,
}

impl Transcript<'_> {
    fn step(&mut self, name: &str, events: Vec<VenueEvent>) {
        let venue = &*self.venue;
        let closed = &venue.closed_trades()[self.seen_closed..];
        self.seen_closed = venue.closed_trades().len();
        let _ = writeln!(self.text, "## {name}");
        for event in &events {
            let _ = writeln!(self.text, "event {event:?}");
        }
        let _ = writeln!(self.text, "position {:?}", venue.position());
        for trade in closed {
            let _ = writeln!(self.text, "closed {trade:?}");
        }
        let _ = writeln!(self.text, "realized {}", venue.realized_points());
    }

    /// Submit `intent`, then show the venue `print`.
    fn fill(&mut self, name: &str, intent: OrderIntent, print: &Trade) {
        let mut events = self.venue.submit(intent);
        events.extend(self.venue.on_trade(print));
        self.step(name, events);
    }

    fn close(&mut self, name: &str, amount: CloseAmount, print: &Trade) {
        let mut events = self.venue.close(amount);
        events.extend(self.venue.on_trade(print));
        self.step(name, events);
    }

    fn print(&mut self, name: &str, print: &Trade) {
        let events = self.venue.on_trade(print);
        self.step(name, events);
    }
}

fn run(venue: &mut dyn TradingVenue) -> String {
    let costs = FillCosts::new(Commission::PerContract(dec(1)), 1, Some(dec(1)), false)
        .expect("valid costs");
    venue.set_fill_costs(costs);
    venue.set_origin(TradeOrigin::Agent("parity".into()));
    venue.seed(&print(1, 100));
    let mut run = Transcript {
        venue,
        text: String::new(),
        seen_closed: 0,
    };
    let long = |quantity, stop, take| market(Side::Buy, quantity, stop, take);
    let short = |quantity, stop, take| market(Side::Sell, quantity, stop, take);
    run.fill("open long 2", long(2, Some(90), Some(130)), &print(2, 101));
    run.print("long exposed to 95", &print(3, 95));
    run.fill("add long 1", long(1, None, Some(140)), &print(4, 104));
    run.close("close part 1", CloseAmount::Partial(dec(1)), &print(5, 110));
    run.fill("sell 1 keeps part", short(1, None, None), &print(6, 113));
    run.fill(
        "reverse to short 2",
        short(3, Some(125), Some(90)),
        &print(7, 107),
    );
    run.print("short exposed to 112", &print(8, 112));
    run.fill("add short 1", short(1, None, None), &print(9, 109));
    run.close("close all", CloseAmount::All, &print(10, 100));
    run.fill("open long 2 again", long(2, None, None), &print(11, 100));
    run.fill("reverse to flat", short(2, None, None), &print(12, 103));
    run.fill(
        "open short 1 stopped",
        short(1, Some(110), None),
        &print(13, 100),
    );
    run.print("stop print", &print(14, 111));
    let events = run.venue.reset();
    run.step("reset", events);
    run.venue.seed(&print(15, 100));
    run.fill(
        "open long 1 after reset",
        long(1, None, None),
        &print(16, 102),
    );
    let events = run.venue.reset();
    run.step("reset open long", events);
    run.text
}

fn assert_transcript(name: &str, actual: &str, expected: &str) {
    assert_eq!(
        actual,
        expected.replace("\r\n", "\n"),
        "{name}: the bookkeeping transcript changed"
    );
}

#[test]
fn the_simulator_books_the_scripted_fills_as_before() {
    let mut sim = Simulator::new();
    assert_transcript(
        "simulator",
        &run(&mut sim),
        include_str!("fixtures/book_parity_sim.txt"),
    );
}

#[test]
fn the_fake_venue_books_the_scripted_fills_as_before() {
    let mut fake = FakeVenue::new();
    assert_transcript(
        "fake venue",
        &run(&mut fake),
        include_str!("fixtures/book_parity_fake.txt"),
    );
}
