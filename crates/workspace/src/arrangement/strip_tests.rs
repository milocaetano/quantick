use super::*;

fn market(tab_id: u64, label: &str) -> MarketShown<'_> {
    MarketShown {
        tab_id,
        label,
        replaying: false,
    }
}

/// `markets` tabs `chip` wide with no gap, beside a Home `labelled` wide.
fn uniform(markets: usize, (room, labelled): (f32, f32), chip: f32, active: usize) -> TabFit {
    let strip = StripRoom {
        room,
        home: (labelled, 30.0),
        gap: 0.0,
        floor: 40.0,
    };
    let natural = vec![chip; markets];
    fit_tabs((&natural, &natural), strip, active)
}

#[test]
fn selected_overflow_market_is_visible_without_changing_identity() {
    assert_eq!(uniform(10, (200.0, 0.0), 100.0, 9).visible, 8..10);
    assert_eq!(uniform(10, (200.0, 0.0), 100.0, 0).visible, 0..2);
    assert_eq!(uniform(1, (500.0, 0.0), 100.0, 0).visible, 0..1);
    assert_eq!(uniform(0, (0.0, 0.0), 100.0, 0).visible, 0..0);
    assert_eq!(uniform(10, (0.0, 0.0), 100.0, 9).visible, 9..10);
}

/// A shown tab keeps its natural width, the gaps counted: what does not
/// fit whole goes to the overflow menu, never clipped.
#[test]
fn a_shown_tab_keeps_its_natural_width_and_the_rest_overflow() {
    let strip = StripRoom {
        room: 500.0,
        home: (0.0, 0.0),
        gap: 4.0,
        floor: 40.0,
    };
    let fit = fit_tabs((&[100.0; 5], &[100.0; 5]), strip, 0);
    assert_eq!((fit.visible, fit.widths), (0..4, vec![100.0; 4]));
    assert!(!fit.home_labelled);
    let mixed = [100.0, 100.0, 320.0, 100.0];
    let fit = fit_tabs((&mixed, &mixed), strip, 0);
    assert_eq!((fit.visible, fit.widths), (0..2, vec![100.0, 100.0]));
    let fit = fit_tabs((&mixed, &mixed), strip, 2);
    assert_eq!((fit.visible, fit.widths), (1..3, vec![100.0, 320.0]));
    let fit = fit_tabs((&[100.0, 60.0], &[100.0, 60.0]), strip, 1);
    assert_eq!((fit.visible, fit.widths), (0..2, vec![100.0, 60.0]));
    assert!(fit.home_labelled);
    // A lone tab wider than the whole strip takes the strip.
    let fit = fit_tabs((&[600.0], &[600.0]), strip, 0);
    assert_eq!((fit.visible, fit.widths), (0..1, vec![496.0]));
    assert!(!fit.home_labelled);
}

/// The room a fit leaves goes to the shown tabs evenly, none past its
/// one-line width; a tab already there gives its share to the rest, and
/// nothing grows while tabs overflow.
#[test]
fn the_room_left_grows_the_tabs_up_to_their_one_line_width() {
    let strip = StripRoom {
        room: 500.0,
        home: (100.0, 30.0),
        gap: 4.0,
        floor: 40.0,
    };
    let grown = |natural: &[f32], roomy: &[f32]| fit_tabs((natural, roomy), strip, 0).widths;
    assert_eq!(
        grown(&[100.0, 100.0], &[300.0, 300.0]),
        vec![196.0, 196.0],
        "fills the room"
    );
    assert_eq!(
        grown(&[100.0, 100.0], &[150.0, 300.0]),
        vec![150.0, 242.0],
        "a capped tab passes its share on"
    );
    assert_eq!(
        grown(&[100.0, 100.0], &[120.0, 110.0]),
        vec![120.0, 110.0],
        "never past one line"
    );
    assert_eq!(
        grown(&[100.0, 100.0], &[100.0, 100.0]),
        vec![100.0, 100.0],
        "one-line tabs stay"
    );
    assert_eq!(
        grown(&[150.0; 3], &[300.0; 3]),
        vec![150.0; 2],
        "overflow: no growth"
    );
}

#[test]
fn the_window_opens_on_a_market_and_home_is_idempotent() {
    let mut surface = StripSurface::default();
    assert!(!surface.is_home());
    assert_eq!(surface.active_chip(3), Some(3));
    surface.show_home(market(1, "BTC"));
    let once = surface.clone();
    surface.show_home(market(1, "BTC"));
    assert_eq!(surface, once);
    assert!(surface.is_home());
    assert_eq!(surface.active_chip(3), None);
    assert_eq!(surface.active_chip(7_u64), None, "or a tab id");
    surface.show_market();
    assert_eq!(surface, StripSurface::default());
}

#[test]
fn home_stays_until_the_active_market_changes_by_any_route() {
    let mut surface = StripSurface::default();
    surface.show_home(market(1, "BTC"));
    surface.observe(&market(1, "BTC"));
    assert!(surface.is_home(), "the same market keeps Home up");

    surface.observe(&market(2, "BTC"));
    assert!(!surface.is_home(), "another tab came forward");

    surface.show_home(market(1, "BTC"));
    surface.observe(&market(1, "ETH"));
    assert!(!surface.is_home(), "the tab changed market");

    surface.show_home(market(1, "BTC"));
    surface.observe(&MarketShown {
        replaying: true,
        ..market(1, "BTC")
    });
    assert!(!surface.is_home(), "the tab began a replay");

    surface.observe(&market(9, "SOL"));
    assert!(!surface.is_home(), "a market on screen stays on screen");
}

#[test]
fn home_refuses_close_and_turns_cycling_into_the_way_back() {
    let keys = TabKeys {
        close_tab: true,
        next: true,
        ..TabKeys::default()
    };
    let mut surface = StripSurface::default();
    assert_eq!(surface.settle_keys(keys), keys, "a market keeps its keys");

    surface.show_home(market(1, "BTC"));
    let close_only = TabKeys {
        close_tab: true,
        new_tab: true,
        ..TabKeys::default()
    };
    let settled = surface.settle_keys(close_only);
    assert!(!settled.close_tab && settled.new_tab);
    assert!(surface.is_home(), "closing nothing stays on Home");

    assert_eq!(surface.settle_keys(keys), TabKeys::default());
    assert!(!surface.is_home(), "and the cycle does not also move a tab");
}

/// The strip's own call: the fit it also hands to the overflow.
fn fits(markets: usize, room: f32, labelled: f32, chip: f32) -> bool {
    uniform(markets, (room, labelled), chip, 0).home_labelled
}

/// With every market closed (`allow_close_last`), nothing competes for the
/// room: the label stays wherever it fits at all.
#[test]
fn no_market_keeps_the_label_whenever_it_fits() {
    for room in [70.0, 71.0, 269.0, 1130.0] {
        assert!(fits(0, room, 70.0, 200.0), "{room} px");
    }
}

#[test]
fn home_keeps_its_label_until_the_market_chips_overflow() {
    // 1130 px of room, a 70 px labelled Home, 200 px chips: five fit.
    assert!(fits(1, 1130.0, 70.0, 200.0));
    assert!(fits(5, 1130.0, 70.0, 200.0));
    assert!(!fits(6, 1130.0, 70.0, 200.0));
    assert!(!fits(9, 1130.0, 70.0, 200.0));
}

/// The width that decides is the labelled one, never the width drawn, so a
/// room that just misses stays missed however the tab is drawn.
#[test]
fn the_rule_cannot_flip_flop_at_the_boundary() {
    let (room, labelled) = (70.0 + 2.0 * 200.0 - 1.0, 70.0);
    for _ in 0..4 {
        assert!(!fits(2, room, labelled, 200.0));
    }
    assert!(fits(2, room + 1.0, labelled, 200.0));
}

/// The logo stands alone exactly when a chip is hidden, or when the one
/// market left would no longer fit beside the label.
#[test]
fn home_is_logo_only_exactly_when_a_chip_is_hidden_or_crushed() {
    assert!(!fits(1, 10.0, 70.0, 200.0), "no room at all");
    assert!(!fits(1, 269.0, 70.0, 200.0));
    assert!(fits(1, 270.0, 70.0, 200.0));
    assert!(!fits(2, 10.0, 70.0, 200.0));
    for room in [0.0, 10.0, 269.0, 270.0, 469.0, 470.0, 1130.0] {
        for markets in 1..=9 {
            for active in 0..markets {
                let fit = uniform(markets, (room, 70.0), 200.0, active);
                assert_eq!(
                    fit.home_labelled,
                    fit.visible.len() == markets && room >= 270.0,
                    "{markets} markets in {room} px"
                );
            }
        }
    }
}

/// Where `n * chip` and the running sum round apart in f32, the label
/// still follows what is shown, so it and the overflow never show together.
#[test]
fn the_label_follows_the_shown_tabs_where_f32_rounding_could_split_them() {
    for (chip, markets, room) in [
        (84.451_7_f32, 7, 591.161_87_f32),
        (141.264_6, 3, 423.793_8),
        (136.460_54, 5, 682.302_7),
    ] {
        let fit = uniform(markets, (room, 0.0), chip, 0);
        assert_eq!(
            fit.home_labelled,
            fit.visible.len() == markets,
            "{chip} x {markets}"
        );
    }
}

/// Each row's link is (replaying, connected, reconnecting, a venue notice
/// asking for attention).
#[test]
fn the_feed_mark_flags_a_lost_feed_or_a_notice_and_never_a_recording() {
    use TabFeed::{Attention, Disconnected, Live, Replay, Stopped};
    for (row, link, feed) in [
        ("connecting", (false, false, false, false), Stopped),
        ("healthy", (false, true, false, false), Live),
        ("reconnecting", (false, false, true, false), Disconnected),
        ("notice, open socket", (false, true, false, true), Attention),
        (
            "notice, no socket",
            (false, false, false, true),
            Disconnected,
        ),
        ("replay, reconnecting", (true, false, true, false), Replay),
        ("replay, notice", (true, true, false, true), Replay),
    ] {
        let (replaying, connected, reconnecting, notice) = link;
        let of = TabFeed::of_link(replaying, connected, reconnecting, notice);
        assert_eq!(of, feed, "{row}");
    }
}

#[test]
fn only_a_recording_is_named_in_words() {
    let all = [
        TabFeed::Live,
        TabFeed::Attention,
        TabFeed::Replay,
        TabFeed::Disconnected,
        TabFeed::Stopped,
    ];
    let named: Vec<_> = all.iter().filter_map(|feed| feed.word()).collect();
    assert_eq!(named, ["Replay"]);
}

#[test]
fn only_a_healthy_live_feed_wears_no_mark() {
    assert!(!TabFeed::Live.marked());
    for feed in [
        TabFeed::Attention,
        TabFeed::Replay,
        TabFeed::Disconnected,
        TabFeed::Stopped,
    ] {
        assert!(feed.marked(), "{feed:?}");
    }
}

#[test]
fn the_hover_names_workspace_symbol_and_venue() {
    assert_eq!(
        tab_hover("Scalp", "WINZ26", "MetaTrader 5 — B3", TabFeed::Live),
        "Scalp · WINZ26 · MetaTrader 5 — B3"
    );
    assert_eq!(
        tab_hover("Default", "BTCUSDT", "Binance", TabFeed::Replay),
        "Default · BTCUSDT · Binance (replay)"
    );
}

#[test]
fn a_chip_label_splits_into_market_and_suffix() {
    assert_eq!(
        chip_parts("WINV26 · MetaTrader 5 — B3"),
        ("WINV26", "MetaTrader 5 — B3")
    );
    assert_eq!(chip_parts("WINV26"), ("WINV26", ""));
}
