use super::*;

fn walk(curve: &[i64]) -> Option<(usize, usize, Decimal)> {
    let curve: Vec<Decimal> = curve.iter().map(|&value| value.into()).collect();
    deepest_drawdown(&curve)
}

#[test]
fn a_curve_that_never_falls_has_no_drawdown() {
    assert_eq!(walk(&[]), None);
    assert_eq!(walk(&[0]), None);
    assert_eq!(walk(&[0, 5, 5, 10]), None);
}

#[test]
fn an_all_losing_curve_falls_from_the_start() {
    assert_eq!(walk(&[0, -3, -7]), Some((0, 2, 7.into())));
}

#[test]
fn ties_keep_the_first_peak_and_the_first_trough() {
    assert_eq!(walk(&[0, 10, 5, 10, 5]), Some((1, 2, 5.into())));
    assert_eq!(walk(&[0, 10, 5, 10, 4]), Some((1, 4, 6.into())));
}

#[test]
fn a_later_deeper_fall_takes_its_own_peak() {
    assert_eq!(walk(&[0, 10, 7, 20, 2]), Some((3, 4, 18.into())));
}
