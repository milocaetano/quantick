use super::*;
use quantick_engine::BarSpec;
use rust_decimal::Decimal;

fn header(identity: PaneIdentity, spec: BarSpec) -> PaneHeader {
    PaneHeader::of(identity, spec.into())
}

fn expected(mark: Option<&'static str>, bars_text: &str) -> PaneHeader {
    PaneHeader {
        mark,
        bars_text: bars_text.to_owned(),
    }
}

#[test]
fn the_flow_pane_is_marked_and_writes_its_bars_in_full() {
    assert_eq!(
        header(PaneIdentity::OrderFlow, BarSpec::Tick(2000)),
        expected(Some("ORDER FLOW"), "Tick · 2000")
    );
    assert_eq!(
        header(PaneIdentity::OrderFlow, BarSpec::Time(60_000)),
        expected(Some("ORDER FLOW"), "Time · 1m")
    );
    assert_eq!(
        header(PaneIdentity::OrderFlow, BarSpec::Volume(Decimal::from(50))),
        expected(Some("ORDER FLOW"), "Volume · 50.0")
    );
}

/// A time pane reads like every other: the kind and its parameter, so the
/// interval sits on the one control that changes it.
#[test]
fn a_time_pane_writes_its_bars_in_full_like_every_pane() {
    assert_eq!(
        header(PaneIdentity::Time, BarSpec::Time(60_000)),
        expected(None, "Time · 1m")
    );
    assert_eq!(
        header(PaneIdentity::Time, BarSpec::Time(300_000)),
        expected(None, "Time · 5m")
    );
    assert_eq!(
        header(PaneIdentity::Time, BarSpec::Tick(4)),
        expected(None, "Tick · 4")
    );
}

/// The tooltip is the name and nothing else: no sentence to read mid-trade.
#[test]
fn every_glyph_is_named_in_a_word_or_two() {
    let words = LayerToggle::ALL.map(LayerToggle::name);
    assert_eq!(
        words,
        [
            "Bubbles",
            "L2",
            "Footprint",
            "Strip",
            "Tape bubbles",
            "Tape L2"
        ]
    );
    for view in [LaneView::Beside, LaneView::CandlesOnly, LaneView::TapeOnly] {
        assert!(view_name(view).split(' ').count() <= 3, "{view:?}");
    }
}

/// Ids come from the declared layer, so the scene can point at one twice.
#[test]
fn a_control_is_named_by_what_it_is() {
    for (control, id) in [
        (HeaderControl::Side(LaneSide::Trail), "side.trail"),
        (HeaderControl::Side(LaneSide::Tape), "side.tape"),
        (
            HeaderControl::Layer(LayerToggle::Footprint),
            "layer.footprint",
        ),
        (
            HeaderControl::Layer(LayerToggle::TapeBubbles),
            "layer.tape_bubbles",
        ),
        (
            HeaderControl::Layer(LayerToggle::TapeHeatmap),
            "layer.tape_heatmap",
        ),
        (HeaderControl::Sample(BubbleSample::Tape), "sample.tape"),
        (HeaderControl::Sample(BubbleSample::Candle), "sample.candle"),
    ] {
        assert_eq!(control.id_in_header(), id);
    }
}

/// Off is not blocked: a blocked glyph keeps its switch and refuses the
/// click, whichever way the switch stands.
#[test]
fn a_blocked_glyph_keeps_its_state_and_refuses_the_click() {
    let glyph = |on, blocked| LayerGlyph {
        toggle: LayerToggle::Heatmap,
        on,
        blocked,
    };
    assert_eq!(glyph(true, None).ink(), GlyphInk::Lit);
    assert_eq!(glyph(false, None).ink(), GlyphInk::Off);
    assert_eq!(
        glyph(true, None).click(),
        Some(HeaderIntent::SetLayer(LayerToggle::Heatmap, false))
    );
    assert_eq!(
        glyph(false, None).click(),
        Some(HeaderIntent::SetLayer(LayerToggle::Heatmap, true))
    );
    let block = quantick_layers::blocks::TAPE_ONLY_CANDLES;
    for on in [true, false] {
        assert_eq!(glyph(on, Some(block)).click(), None);
    }
}

/// A size's place in its range, which the glyph's largest dot grows by.
#[test]
fn a_size_reads_as_its_place_in_the_range() {
    assert_eq!(sample_fraction(MIN_BUBBLE_DISPLAY_SCALE), 0.0);
    assert_eq!(sample_fraction(MAX_BUBBLE_DISPLAY_SCALE), 1.0);
    assert!((sample_fraction(1.0) - 0.75 / 2.75).abs() < 1e-5);
    assert_eq!(sample_fraction(9.0), 1.0);
}

/// Up grows at one `1x` per 40 points, the range holds both ways, and a drag
/// passing near `1x` catches on it: the way back to the default size.
#[test]
fn dragging_a_bubbles_glyph_up_grows_them_within_the_range() {
    assert!((dragged_scale(1.0, 40.0) - 2.0).abs() < 1e-5);
    assert!((dragged_scale(1.0, -20.0) - 0.5).abs() < 1e-5);
    assert_eq!(dragged_scale(1.0, 4_000.0), MAX_BUBBLE_DISPLAY_SCALE);
    assert_eq!(dragged_scale(1.0, -4_000.0), MIN_BUBBLE_DISPLAY_SCALE);
    assert_eq!(dragged_scale(2.0, -38.5), 1.0);
    assert_eq!(dragged_scale(1.0, 1.0), 1.0);
    assert!((dragged_scale(1.0, 4.0) - 1.1).abs() < 1e-5);
    assert_eq!(sample_value_text(1.5), "1.50x");
}

fn widths(strip: f32) -> HeaderWidths {
    HeaderWidths {
        strip,
        mark: 70.0,
        controls: FLOW_CONTROLS_PX,
        side_words: 0.0,
        slot: 120.0,
        chip_with_words: 150.0,
        chip_dots: 48.0,
        market_held: false,
    }
}

/// Only the mark goes; the right end never does.
#[test]
fn a_narrow_strip_with_no_chip_drops_only_the_mark() {
    let line = |strip| HeaderWidths {
        slot: 0.0,
        chip_with_words: 0.0,
        chip_dots: 0.0,
        ..widths(strip)
    };
    let w = line(0.0);
    let everything = w.mark + GROUP_GAP_PX + w.controls;
    let fit = flow_fit(&line(everything));
    assert!(fit.mark);
    assert!(!fit.chip && !fit.slot && !fit.chip_words);
    assert!(!flow_fit(&line(everything - 1.0)).mark);
}

/// The trader's narrow pane, step by step: the slot, the mark, the words,
/// the dots, in that order, and never an overlap.
#[test]
fn a_narrowing_strip_gives_things_up_in_order() {
    let w = widths(0.0);
    let core = w.controls;
    let gap = GROUP_GAP_PX;
    let mark = w.mark + gap;
    let words = w.chip_with_words + gap;
    let dots = w.chip_dots + gap;
    let slot = w.slot + gap;
    let keeps = |strip: f32| {
        let fit = flow_fit(&widths(strip));
        (fit.slot, fit.mark, fit.chip_words, fit.chip)
    };
    assert_eq!(keeps(core + mark + words + slot), (true, true, true, true));
    assert_eq!(keeps(core + mark + words), (false, true, true, true));
    assert_eq!(keeps(core + words), (false, false, true, true));
    assert_eq!(keeps(core + dots), (false, false, false, true));
    assert_eq!(keeps(core + dots - 1.0), (false, false, false, false));
}

/// The words go before the mark and the chip: the control keeps
/// working on its glyphs alone.
#[test]
fn a_narrowing_strip_drops_the_side_words_before_the_mark() {
    let line = |strip| HeaderWidths {
        slot: 0.0,
        chip_with_words: 0.0,
        chip_dots: 0.0,
        side_words: 60.0,
        ..widths(strip)
    };
    let w = line(0.0);
    let without = w.mark + GROUP_GAP_PX + w.controls;
    let keeps = |strip| {
        let fit = flow_fit(&line(strip));
        (fit.side_words, fit.mark)
    };
    assert_eq!(keeps(without + 60.0), (true, true));
    assert_eq!(keeps(without + 59.0), (false, true));
    assert_eq!(keeps(without), (false, true));
    assert_eq!(keeps(without - 1.0), (false, false));
    assert!(!flow_fit(&widths(10_000.0)).side_words, "no words, no flag");
}

/// Held by the market the order turns over: the pills and the mark go first and
/// the words "Market closed" last.
#[test]
fn a_held_tape_keeps_its_words_after_the_status_is_gone() {
    let words = 100.0;
    let line = |strip| HeaderWidths {
        side_words: words,
        market_held: true,
        ..widths(strip)
    };
    let w = line(0.0);
    let core = w.controls;
    let gap = GROUP_GAP_PX;
    let (mark, pills, dots) = (w.mark + gap, w.chip_with_words + gap, w.chip_dots + gap);
    let keeps = |strip: f32| {
        let fit = flow_fit(&line(strip));
        (fit.mark, fit.chip_words, fit.chip, fit.side_words)
    };
    assert_eq!(keeps(core + words + mark + pills), (true, true, true, true));
    assert_eq!(keeps(core + words + pills), (false, true, true, true));
    assert_eq!(keeps(core + words + dots), (false, false, true, true));
    assert_eq!(keeps(core + words), (false, false, false, true));
    assert!(!keeps(core + words - 1.0).3, "and only then the dot");
    let unheld = HeaderWidths {
        market_held: false,
        ..line(core + words)
    };
    let fit = flow_fit(&unheld);
    assert!(fit.chip && !fit.side_words, "an ordinary word goes first");
}

fn state(view: LaneView) -> FlowHeaderState {
    FlowHeaderState {
        view,
        shown_view: view,
        market_held: false,
        candle_sample: None,
        tape_sample: None,
        window: LaneWindow::default(),
        window_reference_ms: None,
        window_setting: LaneWindow::default(),
    }
}

/// Both lit is beside; a click on one puts that side away; the last lit
/// segment stays lit, refuses the click and says why, under one code.
#[test]
fn the_last_lit_segment_stays_lit_and_refuses_the_click() {
    let [trail, tape] = SideSegment::pair(&state(LaneView::Beside));
    assert_eq!((trail.ink, tape.ink), (SegmentInk::Lit, SegmentInk::Lit));
    assert_eq!(
        trail.click(),
        Some(HeaderIntent::SetView(LaneView::TapeOnly))
    );
    assert_eq!(
        tape.click(),
        Some(HeaderIntent::SetView(LaneView::CandlesOnly))
    );
    assert_eq!((trail.note(), tape.note()), (None, None));

    let [trail, tape] = SideSegment::pair(&state(LaneView::CandlesOnly));
    assert_eq!((trail.ink, tape.ink), (SegmentInk::Lit, SegmentInk::Unlit));
    assert_eq!(trail.click(), None);
    assert_eq!(trail.refusal, Some(SideRefusal::LastSideShowing));
    assert_eq!(trail.note(), Some("the last side showing stays"));
    assert_eq!(
        trail.refusal.map(SideRefusal::code),
        Some("the_last_side_showing_stays")
    );
    assert_eq!(tape.click(), Some(HeaderIntent::SetView(LaneView::Beside)));

    let [trail, tape] = SideSegment::pair(&state(LaneView::TapeOnly));
    assert_eq!((trail.ink, tape.ink), (SegmentInk::Unlit, SegmentInk::Lit));
    assert_eq!(tape.click(), None);
    assert_eq!(trail.click(), Some(HeaderIntent::SetView(LaneView::Beside)));
}

/// While the market holds the tape: Tape reads so in its own ink and refuses
/// under its own code, and Trail is the last side showing. Neither click asks
/// for anything, and the view stays what the trader chose.
#[test]
fn a_market_hold_turns_the_tape_segment_and_refuses_both() {
    let held = FlowHeaderState {
        shown_view: LaneView::CandlesOnly,
        market_held: true,
        ..state(LaneView::Beside)
    };
    let [trail, tape] = SideSegment::pair(&held);
    assert_eq!(tape.ink, SegmentInk::MarketClosed);
    assert_eq!(tape.word(), "Market closed");
    assert_eq!(tape.click(), None);
    assert_eq!(tape.refusal.map(SideRefusal::code), Some("market_closed"));
    assert_eq!(trail.ink, SegmentInk::Lit);
    assert_eq!(trail.word(), "Trail");
    assert_eq!(trail.click(), None);
    assert_eq!(
        trail.refusal.map(SideRefusal::code),
        Some("the_last_side_showing_stays")
    );
}

/// The screen says Trail; the wire keeps its words elsewhere.
#[test]
fn the_screen_words_say_trail() {
    assert_eq!(view_name(LaneView::Beside), "Trail and tape");
    assert_eq!(view_name(LaneView::CandlesOnly), "Trail only");
    assert_eq!(view_name(LaneView::TapeOnly), "Tape only");
}

/// The bare band is what the words add to: two bodiless keys 4 px apart, each
/// a 20 px target round its dot, then the bare gear. A worded key pads its
/// 5 px dot 4 either side. The mark brings its rule.
#[test]
fn the_band_measures_its_parts() {
    assert_eq!(segment_px(None), 20.0, "a hand still hits a bare key");
    assert_eq!(segment_px(Some(30.0)), 13.0 + 5.0 + 30.0);
    assert_eq!((key_dot_inset(true), key_dot_inset(false)), (6.5, 10.0));
    assert_eq!(side_words_px([30.0, 40.0]), 28.0 + 38.0);
    assert_eq!(FLOW_CONTROLS_PX, 40.0 + 4.0 + 8.0 + 20.0);
    // The lamp, where a theme offers it, is one more bare key and its gap.
    assert_eq!(flow_controls_px(false), FLOW_CONTROLS_PX);
    assert_eq!(flow_controls_px(true), FLOW_CONTROLS_PX + 4.0 + GEAR_KEY_PX);
    assert_eq!(GEAR_END_PX, 8.0 + 20.0);
    assert_eq!(SEGMENT_HEIGHT_PX, 3.0 + 14.0 + 3.0);
    assert_eq!(mark_px(70.0), 70.0 + 8.0 + 1.0);
    assert_eq!(mark_px(0.0), 0.0, "no mark, no rule");
}

/// Each key's tooltip and scene entry say what its side shows, in the
/// trader's words, whatever the key reads; a refusal only adds its note.
#[test]
fn each_side_describes_what_it_shows() {
    let [trail, tape] = SideSegment::pair(&state(LaneView::Beside));
    assert_eq!(
        trail.description(),
        "Bars with order flow drawn on them: aggression bubbles and the order book (L2) on tick, volume or time bars. Choose the bar type in the TRAIL header."
    );
    assert_eq!(
        tape.description(),
        "Trades as they print, second by second, newest at the right. Aggression bubbles sized by quantity over the order book; green buys at the ask, red sells at the bid. No bars."
    );
    let held = FlowHeaderState {
        market_held: true,
        ..state(LaneView::Beside)
    };
    let tape = SideSegment::of(LaneSide::Tape, &held);
    assert_eq!(tape.word(), MARKET_CLOSED_WORD);
    assert_eq!(tape.description(), TAPE_DESCRIPTION);
    assert_eq!(tape.note(), Some("the first print brings it back"));
}

fn glyph(toggle: LayerToggle, on: bool, blocked: Option<LayerBlock>) -> LayerGlyph {
    LayerGlyph {
        toggle,
        on,
        blocked,
    }
}

/// The capsule's slots by name, a sample right of the glyph it follows.
fn ids(capsule: &Capsule) -> Vec<String> {
    let mut ids = Vec::new();
    for item in capsule.items() {
        ids.push(HeaderControl::Layer(item.glyph.toggle).id_in_header());
        match item.dot {
            Some(SampleDot::At(which, _)) => ids.push(HeaderControl::Sample(which).id_in_header()),
            Some(SampleDot::Off) => ids.push("off.sample".to_owned()),
            None => {}
        }
    }
    ids
}

/// Each flow side lists bubbles then L2, with its sample right of its bubbles,
/// which carry its size too; the trail's ends with the strip, next to the
/// divider. A timeframe pane lists its footprint.
#[test]
fn each_side_holds_its_own_controls() {
    let on = |toggle| glyph(toggle, true, None);
    let candles = Capsule::of(CapsuleSide::Candles, on, Some(1.0));
    assert_eq!(
        ids(&candles),
        [
            "layer.bubbles",
            "sample.candle",
            "layer.heatmap",
            "layer.footprint",
            "layer.live_strip"
        ]
    );
    let tape = Capsule::of(CapsuleSide::Tape, on, Some(1.5));
    assert_eq!(
        ids(&tape),
        ["layer.tape_bubbles", "sample.tape", "layer.tape_heatmap"]
    );
    let samples: Vec<_> = tape.items().map(|item| item.sample).collect();
    assert_eq!(samples, [Some((BubbleSample::Tape, 1.5)), None]);
    let time = Capsule::of(CapsuleSide::Time, on, None);
    assert_eq!(ids(&time), ["layer.footprint"]);
}

/// Book offline takes L2 only; no traded volume takes the bubbles; both gone,
/// the capsule is empty.
#[test]
fn what_the_data_blocks_is_left_out() {
    let book = quantick_layers::blocks::NO_BOOK;
    let volume = quantick_layers::blocks::NO_TRADED_VOLUME;
    let no_book = |toggle| {
        let l2 = matches!(toggle, LayerToggle::Heatmap | LayerToggle::TapeHeatmap);
        glyph(toggle, true, l2.then_some(book))
    };
    assert_eq!(
        ids(&Capsule::of(CapsuleSide::Candles, no_book, Some(1.0))),
        [
            "layer.bubbles",
            "sample.candle",
            "layer.footprint",
            "layer.live_strip"
        ]
    );
    let no_volume = |toggle| {
        let l2 = matches!(toggle, LayerToggle::Heatmap | LayerToggle::TapeHeatmap);
        glyph(toggle, true, (!l2).then_some(volume))
    };
    assert_eq!(
        ids(&Capsule::of(CapsuleSide::Tape, no_volume, Some(1.0))),
        ["layer.tape_heatmap"]
    );
    let nothing = |toggle| glyph(toggle, true, Some(book));
    assert!(Capsule::of(CapsuleSide::Tape, nothing, Some(1.0)).is_empty());
    // The data back, everything is back: the capsule holds no memory.
    let back = |toggle| glyph(toggle, true, None);
    assert_eq!(
        ids(&Capsule::of(CapsuleSide::Tape, back, Some(1.0))).len(),
        3
    );
}

/// With nothing to size, the bubbles glyph stays and carries no size: a drag
/// on it does nothing. Off by hand, the sample's slot stays as a ring; with
/// the bubbles on and nothing to size there is no sample at all.
#[test]
fn a_size_follows_its_bubbles() {
    let off = |toggle| glyph(toggle, false, None);
    let capsule = Capsule::of(CapsuleSide::Tape, off, None);
    assert_eq!(
        ids(&capsule),
        ["layer.tape_bubbles", "off.sample", "layer.tape_heatmap"]
    );
    assert!(capsule.items().all(|item| item.sample.is_none()));
    let on = |toggle| glyph(toggle, true, None);
    assert_eq!(
        ids(&Capsule::of(CapsuleSide::Tape, on, None)),
        ["layer.tape_bubbles", "layer.tape_heatmap"]
    );
}

/// The trail's capsule holds four glyphs and the sample with clear air between
/// them, and a lead-in as wide at either end: 20 px glyph slots on a 26 px pitch.
#[test]
fn a_capsule_measures_its_slots() {
    let on = |toggle| glyph(toggle, true, None);
    let capsule = Capsule::of(CapsuleSide::Candles, on, Some(1.0));
    let width = 4.0 * GLYPH_SLOT_PX + SAMPLE_SLOT_PX + 6.0 * SLOT_GAP_PX;
    assert_eq!(capsule.width_px(), width);
    assert_eq!(GLYPH_SLOT_PX + SLOT_GAP_PX, 26.0, "the pitch");
    assert_eq!(capsule.width_px(), 140.0);
    let tape = Capsule::of(CapsuleSide::Tape, on, Some(1.0));
    assert_eq!(tape.width_px(), 88.0);
}

/// The sample grows with its scale, and its drag is the plain one: up grows at
/// one `1x` per 40 points, the range holds, and nothing catches near `1x`.
#[test]
fn a_sample_grows_with_its_scale_and_drags_without_a_catch() {
    assert_eq!(sample_diameter_px(MIN_BUBBLE_DISPLAY_SCALE), 6.0);
    assert_eq!(sample_diameter_px(MAX_BUBBLE_DISPLAY_SCALE), 22.0);
    assert!(sample_diameter_px(MAX_BUBBLE_DISPLAY_SCALE) <= SAMPLE_SLOT_PX);
    assert!((sample_dragged_scale(1.0, 40.0) - 2.0).abs() < 1e-5);
    assert_eq!(sample_dragged_scale(1.0, 1.25), 1.03125);
    assert_eq!(sample_dragged_scale(1.0, 4_000.0), MAX_BUBBLE_DISPLAY_SCALE);
    assert_eq!(
        sample_dragged_scale(1.0, -4_000.0),
        MIN_BUBBLE_DISPLAY_SCALE
    );
    assert_eq!(SAMPLE_RESET_SCALE, 1.0);
    assert_eq!(BubbleSample::Tape.name(), "Bubble size on the tape");
    assert_eq!(BubbleSample::Candle.name(), "Bubble size on the trail");
}

/// Only the presses that open something ask the window; the rest stay
/// the pane's own writes.
#[test]
fn a_header_press_that_only_opens_something_is_its_ask() {
    let rows = [
        (
            HeaderIntent::OpenLayerSettings(LayerToggle::Footprint),
            Some(PaneAsk::FootprintSettings),
        ),
        (
            HeaderIntent::OpenLayerSettings(LayerToggle::Bubbles),
            Some(PaneAsk::LayerTab(ChartLayer::Bubbles)),
        ),
        (
            HeaderIntent::ToggleSettings,
            Some(PaneAsk::ToggleFlowSettings),
        ),
        (HeaderIntent::SetLayer(LayerToggle::Bubbles, true), None),
    ];
    for (intent, ask) in rows {
        assert_eq!(intent.ask(), ask, "{intent:?}");
    }
}
