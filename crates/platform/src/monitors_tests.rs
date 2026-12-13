use super::*;

#[test]
fn a_non_finite_point_is_on_no_monitor() {
    assert_eq!(monitor_at(f32::NAN, 0.0), None);
    assert_eq!(monitor_at(0.0, f32::INFINITY), None);
}

#[cfg(windows)]
#[test]
fn the_monitor_holding_a_point_is_one_of_the_attached() {
    let attached = monitors();
    if let Some(name) = monitor_at(1.0, 1.0) {
        assert!(attached.contains(&name), "{name} not in {attached:?}");
    }
}
