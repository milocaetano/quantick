use super::*;
fn drop_superseded_inputs(batch: &mut Vec<IndicatorCommand>) {
    let selection = InputSelection::new(batch.iter().enumerate());
    let mut index = 0;
    batch.retain(|command| {
        let keep = selection.keeps(index, command);
        index += 1;
        keep
    });
}
use quantick_engine::{Bar, BarBuilder as _, Side, TickBarBuilder, Trade, golden as engine_golden};
use quantick_indicators::InputValue;
use rust_decimal::Decimal;
fn trade(i: u64) -> Trade {
    Trade {
        agg_id: i,
        timestamp_ms: 1_000 + i as i64 * 100,
        // A deterministic ±2 wiggle so the EMA has something to smooth.
        price: Decimal::from(100 + (i % 5) as i64 - 2),
        quantity: Decimal::ONE,
        side: if i.is_multiple_of(2) {
            Side::Buy
        } else {
            Side::Sell
        },
    }
}

fn bars_and_partial(n_trades: u64, tick: u64) -> (Vec<Bar>, Option<Bar>) {
    let trades: Vec<Trade> = (1..=n_trades).map(trade).collect();
    let mut builder = TickBarBuilder::new(tick);
    let bars = engine_golden::replay(&mut builder, &trades);
    (bars, builder.partial().cloned())
}

/// A slider drag enqueues one `SetInputs` per UI frame; only the newest
/// per slot may run, and other slots' requests must survive untouched.
#[test]
fn set_inputs_coalesces_latest_wins_per_slot() {
    let a = SlotId(1);
    let b = SlotId(2);
    let set = |slot, value| IndicatorCommand::SetInputs {
        slot,
        values: vec![quantick_indicators::InputValue::Int(value)],
        declared: vec![],
    };
    let batch = [
        set(a, 10),
        IndicatorCommand::BarClosed(bars_and_partial(3, 2).0[0].clone().into(), 0),
        set(b, 20),
        set(a, 11),
        set(a, 12),
    ];
    let latest = InputSelection::new(batch.iter().enumerate()).latest;
    assert_eq!(latest.get(&a), Some(&4), "slot A keeps only its newest");
    assert_eq!(latest.get(&b), Some(&2), "slot B is untouched by A's burst");
    assert_eq!(latest.len(), 2);
}

fn set(slot: u64, value: i64) -> IndicatorCommand {
    IndicatorCommand::SetInputs {
        slot: SlotId(slot),
        values: vec![InputValue::Int(value)],
        declared: vec![],
    }
}

fn values(command: &IndicatorCommand) -> Option<(u64, i64)> {
    match command {
        IndicatorCommand::SetInputs { slot, values, .. } => match values.first() {
            Some(InputValue::Int(v)) => Some((slot.0, *v)),
            _ => None,
        },
        _ => None,
    }
}

/// The cost control under applying edits live: a drag that outruns the
/// replay leaves a queue of supersessions, and each one would rebuild and
/// replay the whole history to draw a chart the next command overwrites.
/// Only the last per slot is worth running, and only per *slot* — two
/// indicators tuned in the same batch must both survive.
#[test]
fn only_the_last_input_change_per_slot_survives_a_batch() {
    let mut batch = vec![set(0, 9), set(1, 3), set(0, 20), set(0, 21)];
    drop_superseded_inputs(&mut batch);
    let kept: Vec<_> = batch.iter().filter_map(values).collect();
    assert_eq!(
        kept,
        vec![(1, 3), (0, 21)],
        "one survivor per slot, each at its last position"
    );
}

/// Position is preserved, so coalescing cannot reorder an input change
/// past the Remove that came after it — which would resurrect a slot the
/// same batch deleted.
#[test]
fn coalescing_never_moves_an_edit_past_a_remove() {
    let mut batch = vec![
        set(0, 9),
        set(0, 21),
        IndicatorCommand::Remove(SlotId(0)),
        set(0, 50),
    ];
    drop_superseded_inputs(&mut batch);
    assert_eq!(batch.len(), 2, "one survivor plus the remove");
    assert!(
        matches!(batch[0], IndicatorCommand::Remove(SlotId(0))),
        "the remove still comes first"
    );
    assert_eq!(values(&batch[1]), Some((0, 50)));

    // Nothing to coalesce is left exactly as it came.
    let mut untouched = vec![IndicatorCommand::Remove(SlotId(0))];
    drop_superseded_inputs(&mut untouched);
    assert_eq!(untouched.len(), 1);
}
