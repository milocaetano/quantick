//! What a frame's feed facts do to the account and the desk, on the
//! simulator and on a broker route: one table, every row probed the same way.

use std::path::PathBuf;

use quantick_engine::{Side, Trade};
use quantick_paper::PaperAccount;
use quantick_paper::fake_broker::{TradeMode, broker};
use quantick_sources::sync::{Desync, LinkState, SyncLimits, SyncReading};
use quantick_trading::{Commission, FillCosts};
use rust_decimal::Decimal;

use super::LiveSync;
use crate::paper::{TabPaper, TradeCommand, TradeRefusal};

fn print(agg_id: u64, price: i64) -> Trade {
    Trade {
        agg_id,
        timestamp_ms: i64::try_from(agg_id).expect("small test ids") * 1000,
        price: Decimal::from(price),
        quantity: Decimal::ONE,
        side: Side::Buy,
    }
}

fn late() -> Desync {
    Desync {
        reading: SyncReading::Latency,
        link: LinkState::Up,
        latency_ms: Some(900),
        latency_hop: Some("MT5"),
        latency_at_source: false,
        tape_age_ms: Some(40),
        limits: SyncLimits::default(),
        notice: None,
    }
}

fn paper(real: bool) -> TabPaper {
    let mut account = PaperAccount::with_trades_dir(PathBuf::new());
    if real {
        account.attach_broker(broker(TradeMode::Real).0);
    }
    TabPaper::new(account)
}

/// One row: the route, what the feed declares, whether the frame's gate
/// stands, and what a pointer at 102.4 snaps to and a market buy against a
/// print at 100 does (`None`: refused).
struct Row {
    name: &'static str,
    real: bool,
    tick: Option<i64>,
    slippage_ticks: u32,
    gate: bool,
    snap: Decimal,
    entry: Option<i64>,
}

/// Each sync reaches what it names: a declared positive tick the broker
/// route snaps to, declared costs the simulator prices fills with, and a
/// standing gate that refuses the entry.
#[test]
fn feed_facts_reach_what_they_name() {
    let free = Decimal::new(1024, 1);
    let rows = [
        Row {
            name: "broker snaps to the declared tick",
            real: true,
            tick: Some(5),
            slippage_ticks: 0,
            gate: false,
            snap: Decimal::from(100),
            entry: Some(100),
        },
        Row {
            name: "zero tick is no tick",
            real: true,
            tick: Some(0),
            slippage_ticks: 0,
            gate: false,
            snap: free,
            entry: Some(100),
        },
        Row {
            name: "negative tick is no tick",
            real: true,
            tick: Some(-5),
            slippage_ticks: 0,
            gate: false,
            snap: free,
            entry: Some(100),
        },
        Row {
            name: "undeclared tick",
            real: true,
            tick: None,
            slippage_ticks: 0,
            gate: false,
            snap: free,
            entry: Some(100),
        },
        Row {
            name: "declared slippage prices a simulator fill",
            real: false,
            tick: None,
            slippage_ticks: 1,
            gate: false,
            snap: free,
            entry: Some(101),
        },
        Row {
            name: "standing gate refuses a simulator entry",
            real: false,
            tick: None,
            slippage_ticks: 0,
            gate: true,
            snap: free,
            entry: None,
        },
    ];
    for row in rows {
        let name = row.name;
        let mut paper = paper(row.real);
        let costs = FillCosts::new(
            Commission::Free,
            row.slippage_ticks,
            Some(Decimal::ONE),
            false,
        )
        .expect("valid costs");
        paper.follow_feed(LiveSync::Declared {
            tick: row.tick.map(Decimal::from),
            costs,
        });
        paper.follow_feed(LiveSync::Gate(row.gate.then(late)));
        assert_eq!(paper.account.snap(102.4), row.snap, "{name}: snap");

        paper.seed(&print(0, 100));
        let outcome = paper.execute(TradeCommand::Market { side: Side::Buy });
        paper.on_trade(&print(1, 100));
        let entry = paper.position_summary().map(|open| open.avg_price);
        assert_eq!(entry, row.entry.map(Decimal::from), "{name}: entry");
        let refusal = row.entry.is_none().then(|| TradeRefusal::Paused(late()));
        assert_eq!(outcome.refusal, refusal, "{name}: refusal");
    }
}
