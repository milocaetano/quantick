use super::*;
#[test]
fn a_requested_height_shrinks_to_readable_room_and_recovers_on_resize() {
    let sizing = [PaneSizing::Manual(300.0), PaneSizing::Collapsed];
    for (height, expected) in [
        (600.0, 300.0),
        (300.0, 160.0),
        (240.0, 100.0),
        (239.0, 20.0),
        (600.0, 300.0),
    ] {
        assert_eq!(pane_heights(height, &sizing, 20.0), [expected, 20.0]);
    }
}

#[test]
fn a_partial_manual_height_keeps_priority_over_automatic_panes() {
    assert_eq!(
        pane_heights(300.0, &[PaneSizing::Auto, PaneSizing::Manual(300.0)], 20.0),
        [20.0, 160.0]
    );
}

#[test]
fn enlarged_strips_keep_explicit_priority_and_collapsed_floor() {
    for strip in [24.0, 48.0] {
        let heights = pane_heights(
            400.0,
            &[
                PaneSizing::Auto,
                PaneSizing::Manual(160.0),
                PaneSizing::Collapsed,
            ],
            strip,
        );
        assert_eq!(heights[1], 160.0);
        assert_eq!(heights[2], strip);
        assert!(heights.iter().all(|h| *h >= strip));
        assert!(heights.iter().sum::<f32>() <= 280.0);
    }
}

/// A band too short for every pane folds one to its strip rather than
/// squeezing them all below the readable floor; a tall band opens them all.
#[test]
fn a_short_band_folds_a_pane_and_a_tall_one_opens_every_pane() {
    let strip = super::super::COLLAPSED_PANE_HEIGHT_PX;
    let auto = [PaneSizing::Auto; MAX_PANES];
    let short = pane_heights(400.0, &auto, strip);
    assert_eq!(short.len(), MAX_PANES);
    assert!(short.contains(&strip), "something folds: {short:?}");
    assert!(
        short
            .iter()
            .all(|h| *h == strip || *h >= super::super::MIN_PANE_HEIGHT_PX),
        "nothing open is below the floor: {short:?}"
    );
    let tall = pane_heights(1000.0, &auto, strip);
    assert!(!tall.contains(&strip), "room for every pane: {tall:?}");
}

/// Strips that no longer fit share the band; none reaches past it.
#[test]
fn no_band_is_too_short_to_hold_its_own_panes() {
    let sizing = [
        PaneSizing::Manual(300.0),
        PaneSizing::Auto,
        PaneSizing::Auto,
    ];
    for count in 1..=MAX_PANES {
        for band in [0.0, 1.0, 19.0, 45.0, 59.0, 61.0, 400.0] {
            let (chart, panes) = stack_panes(10.0, band, &sizing[..count], BASE_PANE_HEADER_PX);
            assert!(chart >= 0.0);
            for pane in &panes {
                assert!(
                    pane.top >= 10.0 && pane.bottom() <= 10.0 + band + 0.01,
                    "{count} panes in {band}: {pane:?}"
                );
                assert!(
                    band >= 100.0 || pane.collapsed,
                    "{count} in {band}: {pane:?}"
                );
            }
        }
    }
}
