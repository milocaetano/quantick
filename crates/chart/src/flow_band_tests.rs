use super::*;

const OPEN: FlowHeaderState = FlowHeaderState {
    view: LaneView::Beside,
    shown_view: LaneView::Beside,
    market_held: false,
    candle_sample: None,
    tape_sample: None,
    window: LaneWindow::Auto { zoom: 1.0 },
    window_reference_ms: None,
    window_setting: LaneWindow::Auto { zoom: 1.0 },
};

/// The band is the mock's 26 px, the side headers its 28, and the frame's 3 px
/// closes the left, the right and the bottom around them.
#[test]
fn enlarged_text_grows_both_headers_without_growing_the_frame() {
    let normal = flow_pane_layout(10.0, 20.0, 800.0, 600.0);
    let enlarged = flow_pane_layout_scaled(10.0, 20.0, 800.0, 600.0, 2.0);
    assert_eq!(
        enlarged.band.bottom - enlarged.band.top,
        BAND_HEIGHT_PX * 2.0
    );
    assert_eq!(
        enlarged.side_row.bottom - enlarged.side_row.top,
        SIDE_HEADER_HEIGHT_PX * 2.0
    );
    assert_eq!(enlarged.chart.left, normal.chart.left);
    assert_eq!(enlarged.chart.right, normal.chart.right);
    assert_eq!(enlarged.chart.top, enlarged.side_row.bottom);
    assert!(
        flow_pane_layout_scaled(0.0, 0.0, 4.0, 30.0, 2.0)
            .chart
            .bottom
            >= 30.0
    );
}

#[test]
fn the_pane_carves_band_row_and_chart_inside_the_frame() {
    let layout = flow_pane_layout(100.0, 50.0, 900.0, 650.0);
    assert_eq!(
        layout.band,
        FlowRect {
            left: 100.0,
            top: 50.0,
            right: 900.0,
            bottom: 76.0
        }
    );
    assert_eq!(
        layout.side_row,
        FlowRect {
            left: 103.0,
            top: 76.0,
            right: 897.0,
            bottom: 104.0
        }
    );
    assert_eq!(
        layout.chart,
        FlowRect {
            left: 103.0,
            top: 104.0,
            right: 897.0,
            bottom: 647.0
        }
    );
    assert_eq!(
        layout.header,
        FlowRect {
            left: 100.0,
            top: 50.0,
            right: 900.0,
            bottom: 104.0
        },
        "the band and the side row, down to the chart"
    );
}

/// A pane shorter than its chrome keeps every box the right way up.
#[test]
fn a_short_pane_never_inverts_a_box() {
    let layout = flow_pane_layout(0.0, 0.0, 4.0, 30.0);
    assert_eq!(layout.band.bottom, 26.0);
    assert_eq!(layout.side_row.bottom, 30.0);
    assert_eq!(layout.chart.top, 30.0);
    assert_eq!(layout.chart.bottom, 30.0);
    assert!(layout.chart.left <= layout.chart.right);
}

/// A hidden side has no room, and a side keeps its own edge; a divider on an
/// edge splits nothing.
#[test]
fn the_view_decides_the_sides() {
    let candles = |end| Some((CapsuleSide::Candles, 0.0, end));
    let tape = |start| Some((CapsuleSide::Tape, start, 100.0));
    let sides = |view, divider| flow_sides(Some(view), 0.0, 100.0, divider);
    assert_eq!(
        sides(LaneView::Beside, Some(70.0)),
        [candles(70.0), tape(70.0)]
    );
    assert_eq!(sides(LaneView::Beside, None), [candles(100.0), None]);
    assert_eq!(sides(LaneView::Beside, Some(0.0)), [candles(100.0), None]);
    assert_eq!(sides(LaneView::CandlesOnly, None), [candles(100.0), None]);
    assert_eq!(
        sides(LaneView::CandlesOnly, Some(92.0)),
        [candles(92.0), None]
    );
    assert_eq!(sides(LaneView::TapeOnly, Some(8.0)), [tape(8.0), None]);
    assert_eq!(sides(LaneView::TapeOnly, None), [tape(0.0), None]);
    assert_eq!(
        flow_sides(None, 0.0, 100.0, Some(70.0)),
        [candles(100.0), None]
    );
}

/// The headers split where the sides do; a lone side's header, rail and all,
/// is the whole row.
#[test]
fn the_headers_split_where_the_chart_does() {
    let candles = |end| Some((CapsuleSide::Candles, 0.0, end));
    let tape = |start| Some((CapsuleSide::Tape, start, 100.0));
    let beside = Some(LaneView::Beside);
    let headers = |shown, split| side_headers(shown, 0.0, 100.0, split);
    assert_eq!(headers(beside, Some(70.0)), [candles(70.0), tape(70.0)]);
    assert_eq!(headers(beside, None), [candles(100.0), None]);
    assert_eq!(
        headers(Some(LaneView::CandlesOnly), Some(92.0)),
        [candles(100.0), None],
        "the closed tape's rail is not a side"
    );
    assert_eq!(
        headers(Some(LaneView::TapeOnly), Some(8.0)),
        [tape(0.0), None]
    );
    assert_eq!(headers(None, Some(70.0)), [candles(100.0), None]);
}

/// Beside the tape the strip stands on the trail against the divider, paid
/// for by the trail; the trail alone keeps it at the gutter; the tape alone
/// has none.
#[test]
fn the_strip_is_the_trails() {
    let (beside, alone) = (Some(LaneView::Beside), Some(LaneView::TapeOnly));
    let candles = Some(LaneView::CandlesOnly);
    assert_eq!(
        trail_strip(beside, 0.0, Some(70.0), 10.0),
        Some((60.0, 70.0))
    );
    assert_eq!(trail_strip(beside, 0.0, Some(70.0), 0.0), None);
    assert_eq!(trail_strip(beside, 0.0, None, 10.0), None);
    for view in [candles, alone, None] {
        assert_eq!(trail_strip(view, 0.0, Some(70.0), 10.0), None, "{view:?}");
    }
    assert_eq!(gutter_strip_px(beside, 10.0), 0.0);
    assert_eq!(gutter_strip_px(alone, 10.0), 0.0);
    assert_eq!(gutter_strip_px(candles, 10.0), 10.0);
    assert_eq!(gutter_strip_px(None, 10.0), 10.0);
}

/// The row carries the bars wherever the trail has a header, and only there.
#[test]
fn the_row_carries_bars_with_the_trail() {
    assert!(row_carries_bars(None), "a pane without a tape");
    assert!(row_carries_bars(Some(LaneView::Beside)));
    assert!(row_carries_bars(Some(LaneView::CandlesOnly)));
    assert!(!row_carries_bars(Some(LaneView::TapeOnly)));
}

/// A narrow trail keeps its candles: the strip narrows to what is left past
/// their floor, and goes when nothing is.
#[test]
fn a_narrow_trail_keeps_its_candles_before_the_strip() {
    let beside = Some(LaneView::Beside);
    let floor = TRAIL_CANDLES_MIN_PX;
    let strip = |divider| trail_strip(beside, 100.0, Some(divider), 84.0);
    assert_eq!(strip(300.0), Some((216.0, 300.0)), "room for both");
    assert_eq!(
        strip(150.0),
        Some((100.0 + floor, 150.0)),
        "the strip narrows"
    );
    assert_eq!(strip(100.0 + floor), None, "no room left: the strip goes");
    assert_eq!(strip(105.0), None, "never the candles");
}

fn trail(side: f32) -> SideWidths {
    SideWidths {
        side,
        pad_left: SIDE_PAD_LEFT_PX,
        plate: 40.0,
        bars: 80.0,
        indicators_with_words: 90.0,
        indicators_icon: 30.0,
        window: 0.0,
        capsule: 100.0,
    }
}

/// The word, then the plate, then the bars clip, then the capsule.
#[test]
fn a_narrowing_trail_gives_things_up_in_order() {
    let core = SIDE_PAD_LEFT_PX + 80.0 + SIDE_PAD_RIGHT_PX + SIDE_GAP_PX;
    let plate = 40.0 + SIDE_GAP_PX;
    let capsule = 100.0 + SIDE_GAP_PX;
    let keeps = |side: f32| {
        let fit = side_fit(&trail(side));
        (fit.indicators_words, fit.plate, fit.capsule)
    };
    assert_eq!(keeps(core + 90.0 + plate + capsule), (true, true, true));
    assert_eq!(
        keeps(core + 90.0 + plate + capsule - 1.0),
        (false, true, true)
    );
    assert_eq!(keeps(core + 30.0 + plate + capsule), (false, true, true));
    assert_eq!(keeps(core + 30.0 + capsule), (false, false, true));
    let clipped = core - 80.0 + BARS_MIN_PX;
    assert_eq!(keeps(clipped + 30.0 + capsule), (false, false, true));
    assert_eq!(keeps(clipped + 30.0 + capsule - 1.0), (false, false, false));
}

/// The bars clip away first; only then does the button lose its word. Its
/// icon is in every sum the rule makes, so nothing it drops takes the button.
#[test]
fn the_indicators_button_keeps_its_icon_when_its_word_cannot_fit() {
    let bare = SideWidths {
        plate: 0.0,
        capsule: 0.0,
        ..trail(0.0)
    };
    let least = SIDE_PAD_LEFT_PX + 80.0 + SIDE_GAP_PX + 90.0 + SIDE_PAD_RIGHT_PX;
    let words = |side| side_fit(&SideWidths { side, ..bare }).indicators_words;
    assert!(words(least));
    assert!(!words(least - 1.0));
}

/// A capsule the data emptied asks for no room and is not listed as kept.
#[test]
fn an_empty_capsule_takes_no_room() {
    let fit = side_fit(&SideWidths {
        capsule: 0.0,
        ..trail(500.0)
    });
    assert!(fit.plate && fit.indicators_words && !fit.capsule);
}

/// The plate, then the selector, then the capsule; the second header measures
/// from its own, wider, left end.
#[test]
fn a_narrowing_tape_gives_things_up_in_order() {
    let pads = SECOND_SIDE_PAD_LEFT_PX + SIDE_PAD_RIGHT_PX;
    let widths = |side| SideWidths {
        side,
        pad_left: side_parts(CapsuleSide::Tape, false, true).pad_left,
        plate: 40.0,
        window: 60.0,
        capsule: 78.0,
        ..SideWidths::default()
    };
    let keeps = |side: f32| {
        let fit = side_fit(&widths(side));
        (fit.plate, fit.window, fit.capsule)
    };
    let selector = 60.0 + SIDE_GAP_PX + 78.0;
    let all = 40.0 + SIDE_GAP_PX + selector;
    assert_eq!(keeps(pads + all), (true, true, true));
    assert_eq!(keeps(pads + all - 1.0), (false, true, true));
    assert_eq!(keeps(pads + selector - 1.0), (false, false, true));
    assert_eq!(keeps(pads + 78.0 - 1.0), (false, false, false));
}

/// The trail's header carries the bars; the tape's the window, alone on the
/// pane too, where it has no bars and no indicators; a pane with no tape names
/// no side and docks nothing.
#[test]
fn each_header_carries_its_parts() {
    let parts = |side, first, tape| {
        let p = side_parts(side, first, tape);
        (p.plate, p.bars, p.window, p.capsule, p.pad_left)
    };
    let (candles, tape) = (CapsuleSide::Candles, CapsuleSide::Tape);
    let (first, second) = (SIDE_PAD_LEFT_PX, SECOND_SIDE_PAD_LEFT_PX);
    assert_eq!(parts(candles, true, true), (true, true, false, true, first));
    assert_eq!(parts(tape, false, true), (true, false, true, true, second));
    assert_eq!(parts(tape, true, true), (true, false, true, true, first));
    assert_eq!(
        parts(candles, true, false),
        (false, true, false, false, first)
    );
}

/// Docked 8 px off its header's end, centred above the rule, slots inside: 3.5
/// under the band in a side header, which with the band's own 3 below its
/// switches leaves 6.5 between them.
#[test]
fn a_docked_capsule_stands_against_its_sides_end() {
    let corner = docked_capsule_corner(500.0, 40.0, 40.0 + SIDE_HEADER_HEIGHT_PX, 100.0);
    assert_eq!(corner, Some((392.0, 43.5)));
    assert_eq!(
        docked_slot_origin((392.0, 43.5)),
        (392.0 + crate::pane_header::SLOT_GAP_PX, 44.5),
        "the first icon's lead-in is the gap between icons"
    );
    assert_eq!(DOCKED_CAPSULE_HEIGHT_PX, 20.0);
    let time = docked_capsule_corner(500.0, 0.0, 34.0, 100.0);
    assert_eq!(
        time.map(|c| c.1),
        Some(6.5),
        "a time pane's taller header centres it too"
    );
}

/// A pane too short for its side row clamps the row; the capsule then fits it
/// exactly or goes, and never stands over the band or below the row.
#[test]
fn a_short_pane_keeps_its_capsule_inside_the_row() {
    for height in [0.0, 6.0, 12.0, 20.0, 21.0, 24.0, 40.0, 54.0, 90.0] {
        let row = flow_pane_layout(100.0, 50.0, 900.0, 50.0 + height).side_row;
        let corner = docked_capsule_corner(row.right, row.top, row.bottom, 100.0);
        let fits = row.bottom - row.top >= DOCKED_CAPSULE_HEIGHT_PX + 1.0;
        assert_eq!(corner.is_some(), fits, "{height}");
        if let Some((_, top)) = corner {
            assert!(top >= row.top, "{height}: over the band");
            assert!(
                top + DOCKED_CAPSULE_HEIGHT_PX <= row.bottom,
                "{height}: below the row"
            );
        }
    }
}

/// A time pane's header keeps its capsule's widest room: the footprint glyph in
/// its frame, and the gap before it.
#[test]
fn a_time_header_reserves_its_capsule() {
    let glyph = crate::pane_header::GLYPH_SLOT_PX;
    let frame = 2.0 * CAPSULE_FRAME_X_PX;
    assert_eq!(
        docked_reserve_px(CapsuleSide::Time),
        glyph + frame + SIDE_GAP_PX
    );
}

/// Three dots around the divider's middle.
#[test]
fn the_grip_is_centred() {
    let [a, b, c] = grip_dots(100.0, 300.0);
    assert_eq!(b + GRIP_DOT_PX / 2.0, 200.0);
    assert_eq!((b - a, c - b), (5.0, 5.0));
}

/// Auto, then the presets, one list with the menu; the words are the label's.
#[test]
fn the_selector_lists_auto_and_the_presets() {
    let state = FlowHeaderState {
        window_reference_ms: Some(8_000),
        ..OPEN
    };
    assert_eq!(window_label(&state), "auto (≈ 8 s)");
    let words: Vec<_> = window_options(&state)
        .into_iter()
        .map(|option| (option.label, option.selected))
        .collect();
    let picks: Vec<_> = window_options(&state)
        .into_iter()
        .map(|option| option.pick)
        .collect();
    assert_eq!(picks[0], None, "auto in force picks nothing, zoom kept");
    assert_eq!(picks[1], Some(LaneWindow::Fixed { ms: 10_000 }));
    assert_eq!(
        words,
        [
            ("auto (≈ 8 s)".to_owned(), true),
            ("10 s".to_owned(), false),
            ("30 s".to_owned(), false),
            ("1 min".to_owned(), false),
            ("2 min".to_owned(), false),
            ("5 min".to_owned(), false),
        ]
    );
}

/// A fixed window in force is marked and still filed when picked: the wheel may
/// have reached it without making it the setting.
#[test]
fn a_fixed_window_in_force_is_filed_again() {
    let minute = LaneWindow::Fixed { ms: 60_000 };
    let state = FlowHeaderState {
        window: minute,
        ..OPEN
    };
    let options = window_options(&state);
    assert!(options[3].selected);
    assert_eq!(options[3].pick, Some(minute));
    assert_eq!(options[0].pick, Some(LaneWindow::default()));
}

/// A tape navigated to `auto` over a filed fixed window files `auto` when the
/// selector picks it; filed too, it keeps the zoom.
#[test]
fn auto_over_a_filed_fixed_window_is_filed() {
    let state = FlowHeaderState {
        window: LaneWindow::Auto { zoom: 2.0 },
        window_setting: LaneWindow::Fixed { ms: 60_000 },
        ..OPEN
    };
    assert!(window_options(&state)[0].selected);
    assert_eq!(window_options(&state)[0].pick, Some(LaneWindow::default()));
    let filed = FlowHeaderState {
        window_setting: LaneWindow::Auto { zoom: 2.0 },
        ..state
    };
    assert_eq!(window_options(&filed)[0].pick, None);
}

/// A 15 s stored before the presets moved loads, reads and stays what it is.
#[test]
fn a_stored_window_no_preset_names_still_reads() {
    let state = FlowHeaderState {
        window: LaneWindow::Fixed { ms: 15_000 },
        ..OPEN
    };
    assert_eq!(window_label(&state), "15 s");
    assert!(window_options(&state).iter().all(|option| !option.selected));
}
