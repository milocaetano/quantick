use super::*;
use crate::footprint_projection::regroup;
use quantick_engine::{DEFAULT_LEVEL_CAP, FootprintBuilder, Side, Trade};
use rust_decimal::prelude::FromPrimitive as _;
/// One closed ladder holding `quantities`, one per price level — the
/// shape the heat scale reads, built through the engine rather than by
/// hand so the test cannot drift from what the app actually folds.
fn ladder_of(quantities: &[Decimal]) -> quantick_engine::BarFootprint {
    let mut builder = FootprintBuilder::new(Decimal::ONE, DEFAULT_LEVEL_CAP);
    for (i, qty) in quantities.iter().enumerate() {
        builder.push(&Trade {
            agg_id: i as u64,
            timestamp_ms: i as i64,
            price: Decimal::from(1_000 + i as i64),
            quantity: *qty,
            side: Side::Buy,
        });
    }
    builder.close().expect("a closed ladder")
}

/// The ramp spreads its steps over whatever distribution is on screen.
///
/// This is the claim ranks buy over ratios, and it is worth an assertion
/// because both failure modes shipped once. Measured on a capture, a fixed
/// denominator put 47% of cells in the top step — the brightest colour on
/// screen was also the most common, so nothing stood out against anything
/// — and an earlier reference put nearly all of them on the floor.
///
/// Per-cell volume is heavily skewed, so the test feeds a skewed
/// distribution rather than a flat one: a ramp that only behaves on
/// uniform data would prove nothing about a tape.
#[test]
fn the_heat_ramp_spreads_over_a_skewed_distribution() {
    // A long tail: most rows ordinary, a handful enormous.
    let quantities: Vec<Decimal> = (1..=400)
        .map(|i| {
            let skewed = (f64::from(i) / 400.0).powf(4.0) * 5_000.0 + 1.0;
            Decimal::from_f64(skewed).unwrap_or(Decimal::ONE)
        })
        .collect();
    let ladder = ladder_of(&quantities);
    let scale = heat_scale(std::iter::once(&regroup(&ladder, 1))).expect("a scale");

    let mut population = [0_usize; HEAT_STEP_COUNT];
    for qty in &quantities {
        population[heat_step(*qty, Some(scale))] += 1;
    }
    let total: usize = population.iter().sum();
    assert_eq!(total, quantities.len());

    // Every step is used, and none of them swallows the screen. The top
    // step is deliberately the rarest — it is the one that has to mean
    // something when it appears.
    for (step, count) in population.iter().enumerate() {
        assert!(*count > 0, "step {step} is unreachable: {population:?}");
        let share = 100 * count / total;
        assert!(
            share <= 55,
            "step {step} holds {share}% of the screen: {population:?}"
        );
    }
    assert!(
        population[HEAT_STEP_COUNT - 1] < population[0],
        "the brightest step must be rarer than the floor: {population:?}"
    );
}

/// The cuts rise, so a bigger quantity never lands on a colder colour.
#[test]
fn the_heat_scale_is_monotonic() {
    let quantities: Vec<Decimal> = (1..=200).map(Decimal::from).collect();
    let ladder = ladder_of(&quantities);
    let scale = heat_scale(std::iter::once(&regroup(&ladder, 1))).expect("a scale");
    for pair in scale.windows(2) {
        assert!(pair[1] >= pair[0], "cuts not ascending: {scale:?}");
    }
    let mut previous = 0;
    for qty in &quantities {
        let step = heat_step(*qty, Some(scale));
        assert!(
            step >= previous,
            "step fell at {qty}: {step} after {previous}"
        );
        previous = step;
    }
}

/// Nothing on screen means no scale, and no scale means the floor — never
/// a colour key invented from an empty set.
#[test]
fn an_empty_screen_has_no_heat_scale() {
    assert!(heat_scale(std::iter::empty()).is_none());
    assert_eq!(heat_step(Decimal::from(1_000), None), 0);
}
