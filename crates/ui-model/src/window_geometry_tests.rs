use super::*;

#[test]
fn a_settings_window_is_centred_while_its_size_settles() {
    let mut centring = Centring::new([0.0, 0.0]);
    let mut at = [0.0, 0.0];
    for frame in 0..SETTLE_FRAMES {
        let put = centring.frame(at, [200.0, 100.0], [500.0, 400.0]);
        assert_eq!(put, Some([400.0, 350.0]), "frame {frame}");
        at = [400.0, 350.0];
    }
    assert_eq!(
        centring.frame(at, [200.0, 100.0], [500.0, 400.0]),
        None,
        "settled"
    );
}

#[test]
fn a_window_a_hand_moved_is_left_where_it_is() {
    let mut centring = Centring::new([0.0, 0.0]);
    assert_eq!(
        centring.frame([0.0, 0.0], [200.0, 100.0], [500.0, 400.0]),
        Some([400.0, 350.0])
    );
    assert_eq!(
        centring.frame([40.0, 60.0], [200.0, 100.0], [500.0, 400.0]),
        None,
        "dragged"
    );
    assert_eq!(
        centring.frame([400.0, 350.0], [200.0, 100.0], [500.0, 400.0]),
        None,
        "stays free"
    );
}
