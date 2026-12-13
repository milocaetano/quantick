use super::*;

#[test]
fn the_step_is_the_smallest_round_one_that_keeps_the_floor() {
    // 800 px over 400 price units: 2 px per unit, so 40 px needs 20.
    assert_eq!(step(75_400.0, 75_800.0, 800.0, 40.0), Some(20.0));
    // 45 px needs 22.5: 25 is the next round step.
    assert_eq!(step(75_400.0, 75_800.0, 800.0, 45.0), Some(25.0));
    // 61 px needs 30.5: 40, the step TradingView's light chart shows.
    assert_eq!(step(75_400.0, 75_800.0, 800.0, 61.0), Some(40.0));
    // 81 px needs 40.5: 50.
    assert_eq!(step(75_400.0, 75_800.0, 800.0, 81.0), Some(50.0));
    // Fractions round the same way: 40 px needs 0.004, itself round.
    let fine = step(1.0, 1.1, 1000.0, 40.0).unwrap();
    assert!((fine - 0.004).abs() < 1e-12, "{fine}");
    let finer = step(1.0, 1.1, 1000.0, 41.0).unwrap();
    assert!((finer - 0.005).abs() < 1e-12, "{finer}");
}

#[test]
fn lines_stand_between_one_and_two_floors_apart() {
    for height in [200.0_f32, 517.0, 800.0, 1333.0] {
        for span in [0.37, 12.0, 400.0, 9_999.0] {
            let step = step(100.0, 100.0 + span, height, 40.0).unwrap();
            let spacing = step / span * f64::from(height);
            assert!(
                (40.0..80.0001).contains(&spacing),
                "{height} {span}: {spacing}"
            );
        }
    }
}

#[test]
fn ticks_are_exact_multiples_inside_the_range() {
    let ticks = ticks(75_401.3, 75_799.0, 800.0, 40.0);
    assert_eq!(ticks.first(), Some(&75_420.0));
    assert_eq!(ticks.last(), Some(&75_780.0));
    assert_eq!(ticks.len(), 19);
    assert!(ticks.windows(2).all(|pair| pair[1] - pair[0] == 20.0));
}

#[test]
fn degenerate_axes_draw_nothing() {
    assert!(ticks(1.0, 1.0, 800.0, 40.0).is_empty());
    assert!(ticks(2.0, 1.0, 800.0, 40.0).is_empty());
    assert!(ticks(1.0, 2.0, 0.0, 40.0).is_empty());
    assert!(ticks(1.0, 2.0, 800.0, 0.0).is_empty());
    assert!(ticks(f64::NAN, 2.0, 800.0, 40.0).is_empty());
    assert!(ticks(1.0, 2.0, f32::INFINITY, 40.0).is_empty());
    assert!(ticks(0.0, 1e12, 1e9, 1e-9).len() <= MAX_LINES);
}
