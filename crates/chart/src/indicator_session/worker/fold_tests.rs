//! [`fold_parked`]: which parked indicator commands a newer one may absorb.

use super::*;
use crate::indicator_session::SlotId;
use quantick_engine::Side;
use quantick_engine::{Bar, Trade};
use quantick_indicators::InputValue;
use rust_decimal::Decimal;

fn print(id: u64) -> Trade {
    Trade {
        agg_id: id,
        timestamp_ms: 1_000 + id as i64,
        price: Decimal::from(100),
        quantity: Decimal::ONE,
        side: Side::Buy,
    }
}

fn forming(ids: std::ops::RangeInclusive<u64>) -> Option<Bar> {
    let run: Vec<Trade> = ids.map(print).collect();
    let mut bar = Bar::opened_by(&run[0]);
    for trade in &run[1..] {
        bar.extend(trade);
    }
    Some(bar)
}

fn partial(bar: Option<Bar>) -> IndicatorCommand {
    IndicatorCommand::PartialUpdated {
        partial: bar.map(Into::into),
    }
}

/// The newest forming bar is the only one worth previewing, a vanished one
/// included.
#[test]
fn a_forming_update_replaces_the_one_before_it() {
    for (older, newer) in [
        (forming(1..=3), forming(1..=5)),
        (forming(1..=3), None),
        (None, forming(1..=2)),
    ] {
        let expected = newer.clone().map(quantick_indicators::FootprintBar::from);
        let mut parked = partial(older);
        assert!(fold_parked(&mut parked, partial(newer)).is_none());
        assert!(
            matches!(&parked, IndicatorCommand::PartialUpdated { partial } if *partial == expected)
        );
    }
}

#[test]
fn inputs_fold_per_slot_and_replays_fold_into_the_newest_replay() {
    let set = |slot, value| IndicatorCommand::SetInputs {
        slot: SlotId(slot),
        values: vec![InputValue::Int(value)],
        declared: vec![],
    };
    let mut older = set(1, 10);
    assert!(fold_parked(&mut older, set(1, 20)).is_none());
    assert!(
        matches!(&older, IndicatorCommand::SetInputs { values, .. } if values == &vec![InputValue::Int(20)])
    );
    assert!(
        fold_parked(&mut older, set(2, 30)).is_some(),
        "another slot"
    );

    let mut replay = IndicatorCommand::Backfilled(Vec::new());
    let newest = forming(1..=2);
    assert!(
        fold_parked(
            &mut replay,
            IndicatorCommand::Rebuild(Vec::new(), newest.clone().map(Into::into))
        )
        .is_none()
    );
    assert!(
        matches!(&replay, IndicatorCommand::Rebuild(_, partial) if partial == &newest.map(Into::into))
    );
}

#[test]
fn closed_bars_and_lifecycle_commands_never_fold() {
    let bar = forming(1..=2).expect("a bar");
    let mut older = IndicatorCommand::BarClosed(bar.clone().into(), 0);
    assert!(
        fold_parked(
            &mut older,
            IndicatorCommand::BarClosed(bar.clone().into(), 0)
        )
        .is_some()
    );
    assert!(fold_parked(&mut older, partial(forming(3..=3))).is_some());
    let mut forming_update = partial(forming(1..=2));
    assert!(
        fold_parked(
            &mut forming_update,
            IndicatorCommand::BarClosed(bar.into(), 0)
        )
        .is_some()
    );
    assert!(fold_parked(&mut forming_update, IndicatorCommand::Remove(SlotId(1))).is_some());
}
