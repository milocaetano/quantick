//! Packed reductions against the plain list they stand for.
use super::*;
use crate::grouping::LiquidityTransition;
use crate::interaction::liquidity_events;

/// `count` reductions of a busy book, five at one instant, from `start_ms`
/// on: ids and shares as the sweep gives them.
fn reductions(count: i64, start_ms: i64) -> Vec<LiquidityEvent> {
    let transitions: Vec<_> = (0..count)
        .map(|n| {
            let before = Decimal::new(7 + n * 7_919 % 90_000, 3);
            LiquidityTransition {
                generation: 1 + n as u64 / 9_000,
                side: [RestingSide::Bid, RestingSide::Ask][usize::from(n % 3 == 2)],
                price_bucket: Decimal::new(870_000 + n * 37 % 2_000 * 5, 1),
                timestamp_ms: start_ms + n / 5 * 20,
                before,
                after: match n % 4 {
                    0 => Decimal::ZERO,
                    1 => Decimal::new(0, 3),
                    _ => before / Decimal::TWO,
                },
            }
        })
        .collect();
    liquidity_events(&transitions)
}

#[test]
fn packed_reductions_come_out_as_the_plain_list() {
    let mut extreme = reductions(3, 0);
    for (event, timestamp_ms) in extreme.iter_mut().zip([i64::MIN, 0, i64::MAX]) {
        event.timestamp_ms = timestamp_ms;
        event.generation = u64::MAX;
        event.price_bucket = Decimal::MIN;
        event.before = Decimal::MAX;
        event.after = Decimal::ZERO;
        event.removed = Decimal::MAX;
        event.full_removal = true;
    }
    let packed = Packed::new(&extreme);
    assert_eq!(packed.events().collect::<Vec<_>>(), extreme);

    let plain = reductions(3 * CHUNK as i64 + 100, 1_000);
    let last_ms = plain.last().unwrap().timestamp_ms;
    let mut packed = HandedReductions::default();
    for some in plain[5_000..].chunks(333) {
        packed.extend(some.to_vec());
    }
    packed.prepend(plain[..5_000].to_vec());
    assert_eq!(packed.iter().collect::<Vec<_>>(), plain);
    // The scale of a quantity is text on the wire: it stays too.
    let scales =
        |event: &LiquidityEvent| [event.before, event.after, event.removed].map(|q| q.scale());
    assert!((packed.iter().map(|event| scales(&event))).eq(plain.iter().map(scales)));

    let marks = [
        0,
        1_000,
        9_999,
        17_380,
        30_000,
        last_ms - 20,
        last_ms,
        i64::MAX,
    ];
    for (index, &after_ms) in marks.iter().enumerate() {
        let kept = |from: i64, to: i64| -> Vec<_> {
            let inside = |event: &&LiquidityEvent| (from..=to).contains(&event.timestamp_ms);
            plain.iter().filter(inside).cloned().collect()
        };
        assert_eq!(packed.since(after_ms), kept(after_ms, i64::MAX));
        for &through_ms in &marks[index..] {
            let part = packed.between(after_ms, through_ms);
            let mut expected = kept(after_ms.saturating_add(1), through_ms);
            expected.retain(|event| event.timestamp_ms > after_ms);
            let read: Vec<_> = part.iter().collect();
            assert_eq!(read, expected, "{after_ms}..{through_ms}");
            expected.retain(|event| event.timestamp_ms >= 20_000);
            assert_eq!(part.since(20_000), expected);
        }
        let mut dropped = packed.clone();
        dropped.drop_through(after_ms);
        assert_eq!(dropped, packed.between(after_ms, i64::MAX));
    }
}

/// ```sh
/// cargo test --release -p quantick-orderflow handed_reductions_cost -- --ignored --nocapture
/// ```
#[test]
#[ignore = "manual measurement; run in release"]
fn handed_reductions_cost() {
    let plain = reductions(1_500_000, 0);
    let packed = HandedReductions::from(plain.clone());
    println!(
        "{} B plain, {} B packed",
        size_of_val(plain.as_slice()),
        packed.bytes()
    );
    let median_ms = |copy: &dyn Fn() -> usize| {
        let mut laps: Vec<f64> = (0..9)
            .map(|_| {
                let started = std::time::Instant::now();
                std::hint::black_box(copy());
                started.elapsed().as_secs_f64() * 1_000.0
            })
            .collect();
        laps.sort_by(f64::total_cmp);
        laps[4]
    };
    // The list before packing: chunk by chunk into a growing vector.
    let chunked = || {
        let mut events = Vec::new();
        for chunk in plain.chunks(CHUNK) {
            events.extend_from_slice(chunk);
        }
        events.len()
    };
    println!(
        "whole list: {:.1} ms plain, {:.1} ms packed",
        median_ms(&chunked),
        median_ms(&|| packed.since(0).len())
    );
}
