use super::*;

#[test]
fn a_titled_window_adds_its_frame_and_title_bar_to_the_content() {
    let rows = [
        (
            "default content",
            [340.0, 420.0],
            [12.0, 12.0],
            30.0,
            [352.0, 462.0],
        ),
        (
            "width only",
            [520.0, 0.0],
            [12.0, 12.0],
            30.0,
            [532.0, 42.0],
        ),
        ("no chrome", [100.0, 50.0], [0.0, 0.0], 0.0, [100.0, 50.0]),
    ];
    for (row, content, frame, title, expected) in rows {
        assert_eq!(titled_window(content, frame, title), expected, "{row}");
    }
    assert_eq!(title_bar(18.0, 12.0), 30.0);
}

#[test]
fn a_popup_under_a_widget_fills_its_width_frame_included() {
    assert_eq!(popup_under(120.0, 12.0), 108.0);
}

#[test]
fn only_a_room_with_area_is_noted() {
    let rows = [
        ("room left", [800.0, 600.0], true),
        ("spent width", [0.0, 600.0], false),
        ("spent height", [800.0, 0.0], false),
        ("overdrawn", [-1.0, 600.0], false),
    ];
    for (row, size, kept) in rows {
        assert_eq!(keeps_panel_room(size), kept, "{row}");
    }
}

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
