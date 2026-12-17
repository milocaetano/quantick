use crate::panel_test_support::TestPass as _;
use crate::paper_report::{ReportHarness as _, ReportTestControls as _};
// The paper host's window-side tests: what `crate::paper_trading` paints and
// how it reads the window's input. What the tab's paper decides alone - the
// reversal, the ticket's refusal, the ruler following the symbol - is tested
// in `quantick_session::paper_tests`; the desk's rules in `quantick_paper`.
// They live here, not as a child of `paper_trading`, so `paper_trading.rs`
// carries no test-only code.

mod layout_tests;

use eframe::egui;
use quantick_engine::{Side, Trade};
use quantick_paper::desk::PaperControl;
use quantick_trading::{Command, EntryKind};
use rust_decimal::Decimal;

use crate::chart::PriceScale;
use crate::paper_trading::paint_ctx::cmd_preview_layout;
use crate::paper_trading::*;
// The desk's vocabulary and geometry, which the tests below arrange and
// measure against; the rules themselves are tested in `quantick_paper`.
use quantick_engine::civil::TzOffset;
use quantick_paper::desk::PaperDrag;
use quantick_paper::desk::geometry::{TAG_BUTTON_PX, TAG_GAP_PX};

fn print(agg_id: u64, price: i64) -> Trade {
    Trade {
        agg_id,
        timestamp_ms: i64::try_from(agg_id).expect("small test ids") * 1000,
        price: Decimal::from(price),
        quantity: Decimal::ONE,
        side: Side::Buy,
    }
}

/// Esc puts the ruler away - but only once the gestures it was already
/// for have nothing to cancel. A standing distance must not shadow
/// disarming an order.
#[test]
fn escape_clears_the_ruler_but_only_after_an_armed_placement() {
    let mut paper = PaperTrading::new();
    paper.seed(&print(0, 100));
    let (chart, scale) = chart_and_scale(80.0, 120.0);
    paper.handle_chart_input(&ruler_frame(chart, &scale, egui::pos2(400.0, 250.0), 40.0));
    assert_eq!(paper.desk.ruler.notches, 1, "the ruler stands");
    paper.desk.armed = Some(ArmedPlacement {
        side: Side::Buy,
        kind: EntryKind::Limit,
    });

    assert!(paper.cancel_interaction(), "the first press has work to do");
    assert!(paper.desk.armed.is_none(), "and it disarmed the placement");
    assert_eq!(
        paper.desk.ruler.notches, 1,
        "the distance survives - it was not what the trader was cancelling"
    );

    assert!(
        paper.cancel_interaction(),
        "the second press reaches the ruler"
    );
    assert_eq!(paper.desk.ruler.notches, 0);
    assert!(
        !paper.cancel_interaction(),
        "and then there is nothing left"
    );
}

/// A frame with the aim's modifier held and wheel travel to spend.
fn ruler_frame<'a>(
    chart: egui::Rect,
    scale: &'a PriceScale,
    pointer: egui::Pos2,
    scroll_y: f32,
) -> ChartInput<'a> {
    ChartInput {
        chart,
        aim_area: chart,
        scale: Some(scale),
        pointer: Some(pointer),
        primary_pressed: false,
        primary_down: false,
        primary_released: false,
        modifiers: egui::Modifiers {
            shift: true,
            ..Default::default()
        },
        canvas_claimed: false,
        on_chrome: false,
        scroll_y,
        middle_pressed: false,
        layer_visible: true,
    }
}

fn chart_and_scale(lo: f64, hi: f64) -> (egui::Rect, PriceScale) {
    let chart = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(800.0, 400.0));
    (chart, PriceScale::from_range(lo, hi, 0.0, 400.0))
}

/// One pointer frame mid-chart, where nothing right-anchored lives.
fn frame<'a>(
    chart: egui::Rect,
    scale: &'a PriceScale,
    y: f32,
    pressed: bool,
    down: bool,
    released: bool,
) -> ChartInput<'a> {
    frame_at(chart, scale, egui::pos2(400.0, y), pressed, down, released)
}

/// One pointer frame at an exact position — for the controls that live
/// against the plot's right edge, which `frame`'s mid-chart x misses.
fn frame_at<'a>(
    chart: egui::Rect,
    scale: &'a PriceScale,
    pointer: egui::Pos2,
    pressed: bool,
    down: bool,
    released: bool,
) -> ChartInput<'a> {
    ChartInput {
        chart,
        aim_area: chart,
        scale: Some(scale),
        pointer: Some(pointer),
        primary_pressed: pressed,
        primary_down: down,
        primary_released: released,
        modifiers: egui::Modifiers::default(),
        canvas_claimed: false,
        on_chrome: false,
        scroll_y: 0.0,
        middle_pressed: false,
        layer_visible: true,
    }
}

/// A `frame` with held modifiers and a free pointer — the cmd-trading
/// gesture's shape of input.
fn cmd_frame<'a>(
    chart: egui::Rect,
    scale: &'a PriceScale,
    pointer: egui::Pos2,
    modifiers: egui::Modifiers,
    pressed: bool,
) -> ChartInput<'a> {
    ChartInput {
        chart,
        aim_area: chart,
        scale: Some(scale),
        pointer: Some(pointer),
        primary_pressed: pressed,
        primary_down: pressed,
        primary_released: false,
        modifiers,
        canvas_claimed: false,
        on_chrome: false,
        scroll_y: 0.0,
        middle_pressed: false,
        layer_visible: true,
    }
}

#[test]
fn an_armed_click_places_the_order_at_the_clicked_price_and_disarms() {
    let mut paper = PaperTrading::new();
    paper.seed(&print(0, 100));
    paper.desk.armed = Some(ArmedPlacement {
        side: Side::Buy,
        kind: EntryKind::Limit,
    });
    let (chart, scale) = chart_and_scale(90.0, 110.0);
    // y = 300 sits at price 95 on this scale.
    let consumed = paper.handle_chart_input(&frame(chart, &scale, 300.0, true, true, false));
    assert!(consumed, "the armed click never reaches the chart pan");
    assert!(paper.desk.armed.is_none(), "a successful placement disarms");
    assert_eq!(paper.account.venue().working_orders().len(), 1);
    assert_eq!(
        paper.account.venue().working_orders()[0].price,
        Some(Decimal::from(95))
    );
}

/// The lines say what a press would do before it happens (audit M3/M4):
/// draggable levels wear the resize cursor, an entry line with a
/// missing leg offers the create-drag, and empty tape asks nothing.
#[test]
fn hover_cursors_announce_draggable_and_creatable_lines() {
    let mut paper = PaperTrading::new();
    paper.seed(&print(0, 100));
    paper.desk.ticket.stop_offset_text = "10".to_owned();
    paper.market(Side::Buy);
    paper.on_trade(&print(1, 100));
    let (chart, scale) = chart_and_scale(80.0, 120.0);
    assert_eq!(
        paper.hover_cursor(egui::pos2(400.0, 300.0), chart, &scale),
        Some(egui::CursorIcon::ResizeVertical),
        "the stop at 90 sits at y 300 and drags"
    );
    assert_eq!(
        paper.hover_cursor(egui::pos2(400.0, 200.0), chart, &scale),
        Some(egui::CursorIcon::PointingHand),
        "the entry at 100 is a click that flips money and points; a pull still grows the take profit"
    );
    assert_eq!(
        paper.hover_cursor(egui::pos2(400.0, 40.0), chart, &scale),
        None,
        "empty tape belongs to the chart"
    );
}

/// Off-screen render proof (for environments where no window can
/// present): the preview paints a dashed line, a label carrying
/// side+kind+qty, and the gutter chip with the snapped price.
#[test]
fn the_cmd_preview_paints_line_label_and_price_chip() {
    let shift = egui::Modifiers {
        shift: true,
        ..Default::default()
    };
    let mut paper = PaperTrading::new();
    paper.seed(&print(0, 100));
    let (chart, scale) = chart_and_scale(80.0, 120.0);
    paper.handle_chart_input(&cmd_frame(
        chart,
        &scale,
        egui::pos2(400.0, 300.0),
        shift,
        false,
    ));
    assert!(
        paper.desk.gesture.cmd_preview.is_some(),
        "the held key builds a preview"
    );

    let shapes = layer_shapes(&paper, chart, &scale, Some(egui::pos2(400.0, 300.0)));
    assert!(shapes.contains("BUY"), "the label names the side: {shapes}");
    assert!(
        shapes.contains("90"),
        "the gutter chip carries the snapped price"
    );
    let segments = shapes.matches("LineSegment").count();
    assert!(
        segments >= 8,
        "a dashed line paints as many short segments, got {segments}"
    );
}

/// A pointer from another pane's band paints nothing here: the label
/// rides an x, so laying it out against a band that does not hold that
/// x would put a click target off the end of the plot.
#[test]
fn the_aim_paints_only_in_the_band_it_was_aimed_in() {
    let shift = egui::Modifiers {
        shift: true,
        ..Default::default()
    };
    let mut paper = PaperTrading::new();
    paper.seed(&print(0, 100));
    let (chart, scale) = chart_and_scale(80.0, 120.0);
    paper.handle_chart_input(&cmd_frame(
        chart,
        &scale,
        egui::pos2(700.0, 300.0),
        shift,
        false,
    ));
    assert!(
        paper.desk.gesture.cmd_preview.is_some(),
        "aimed on this band"
    );

    // The same simulator drawn against a narrower band — the other
    // pane of a split, whose right edge stops short of that x.
    let other = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(400.0, 400.0));
    let shapes = layer_shapes(&paper, other, &scale, Some(egui::pos2(700.0, 300.0)));
    assert!(
        !shapes.contains("BUY"),
        "a foreign pointer paints no label: {shapes}"
    );
}

/// Paint one frame of the paper layer and return its shape dump — the
/// off-screen render proof the tag tests read.
fn layer_shapes(
    paper: &PaperTrading,
    chart: egui::Rect,
    scale: &PriceScale,
    pointer: Option<egui::Pos2>,
) -> String {
    format!(
        "{:?}",
        layer_output(&egui::Context::default(), paper, chart, scale, pointer)
    )
}

/// The shapes one frame of the paper layer paints in `ctx`'s palette.
fn layer_output(
    ctx: &egui::Context,
    paper: &PaperTrading,
    chart: egui::Rect,
    scale: &PriceScale,
    pointer: Option<egui::Pos2>,
) -> Vec<egui::epaint::ClippedShape> {
    let output = ctx.test_pass(egui::RawInput::default(), |ctx| {
        let painter = ctx.layer_painter(egui::LayerId::background());
        paper.draw_layer(
            &painter,
            chart,
            chart.right(),
            chart.right(),
            scale,
            None,
            pointer,
            pointer.is_some(),
        );
    });
    output.shapes
}

/// The overlay resolves in the pane's surface palette (`theme::get` under the
/// pane's scope), not the window's: in Light the window lays the order plate
/// under a working order's line, the slate surface keeps the accent. Every
/// colour and placement per theme is pinned by `quantick_chart::paper_scene`'s
/// goldens.
#[test]
fn the_overlay_resolves_in_the_pane_surface_palette() {
    let ctx = egui::Context::default();
    let mut appearance = quantick_appearance::Appearance::default();
    appearance.apply(quantick_appearance::LIGHT).unwrap();
    crate::theme::sync(&ctx, &appearance);
    let (window, surface) = (crate::theme::get(&ctx), crate::theme::bookmap(&ctx));
    assert_ne!(
        window.order_plate(),
        surface.accent(),
        "the palettes must disagree for this test to tell them apart"
    );
    let _scope = crate::theme::scope(&ctx, surface.clone());
    let mut paper = PaperTrading::new();
    paper.seed(&print(0, 100));
    let (chart, scale) = chart_and_scale(80.0, 120.0);
    assert!(paper.place_resting(Side::Buy, EntryKind::Limit, 90.0));
    let lines: Vec<_> = layer_output(&ctx, &paper, chart, &scale, None)
        .into_iter()
        .filter_map(|clipped| match clipped.shape {
            egui::Shape::LineSegment { stroke, .. } => Some(stroke.color),
            _ => None,
        })
        .collect();
    let accent = surface.accent();
    assert!(
        !lines.is_empty() && lines.iter().all(|color| *color == accent),
        "{lines:?}"
    );
}

/// A resting order rests as a pill and opens under the pointer: the
/// full tag used to sit over the candles at the live price all
/// session. The pill still names side, kind and size — an order line
/// is accent-coloured whatever its side, so dropping the word would
/// leave the chart unable to say what waits there. Off-screen render
/// proof.
#[test]
fn a_resting_order_tag_is_a_pill_until_the_pointer_reaches_it() {
    let mut paper = PaperTrading::new();
    paper.seed(&print(0, 100));
    let (chart, scale) = chart_and_scale(80.0, 120.0);
    // A buy limit at 90 — y 300 on this scale.
    assert!(paper.place_resting(Side::Buy, EntryKind::Limit, 90.0));
    let id = paper.working_orders()[0].id.0;

    // The frame the pointer arrives in is the frame that decides; the
    // paint reads that decision rather than re-asking its own pointer.
    let frame_at = |paper: &mut PaperTrading, y: f32| {
        paper.handle_chart_input(&cmd_frame(
            chart,
            &scale,
            egui::pos2(400.0, y),
            egui::Modifiers::default(),
            false,
        ));
        layer_shapes(paper, chart, &scale, Some(egui::pos2(400.0, y)))
    };

    let resting = frame_at(&mut paper, 60.0);
    assert!(
        resting.contains("BUY LMT 1"),
        "the pill still names side, kind and size: {resting}"
    );
    assert!(
        !resting.contains(&format!("#{id}")),
        "the id waits until you mean to act on it: {resting}"
    );
    assert!(
        !resting.contains("@ 90"),
        "the price is the gutter chip's job: {resting}"
    );
    assert!(!resting.contains('×'), "and no ✕ over the candles");

    let opened = frame_at(&mut paper, 300.0);
    assert!(
        opened.contains(&format!("#{id} BUY LMT 1 @ 90")),
        "reaching for it states the order whole: {opened}"
    );
    assert!(opened.contains('×'), "…and offers the cancel: {opened}");
}

/// The ✕ and its press are one thing, checked the only way that means
/// anything: sweep a pointer down the ✕ column, and for every stop ask
/// **the painter** whether a ✕ came out and **`control_at`** whether a
/// cancel is offered. Both sides run off one `handle_chart_input`, so
/// this fails the moment they are handed different pointers, different
/// rects, or different `dragged` terms again.
#[test]
fn a_tag_offers_its_cancel_exactly_while_it_paints_one() {
    let mut paper = PaperTrading::new();
    paper.seed(&print(0, 100));
    let (chart, scale) = chart_and_scale(80.0, 120.0);
    // Two orders: one near the top edge, where `clamp_tag_center`
    // pushes the tag off its own line and the two rows part company,
    // and one mid-plot where they coincide. Above the mark a buy rests
    // as a stop, below it as a limit.
    assert!(paper.place_resting(Side::Buy, EntryKind::Stop, 119.5));
    assert!(paper.place_resting(Side::Buy, EntryKind::Limit, 90.0));
    let x = chart.right() - TAG_GAP_PX - TAG_BUTTON_PX / 2.0;
    let mut painted_anywhere = false;
    for step in -4_i16..=84 {
        let pointer = egui::pos2(x, f32::from(step) * 5.0);
        paper.handle_chart_input(&cmd_frame(
            chart,
            &scale,
            pointer,
            egui::Modifiers::default(),
            false,
        ));
        let painted = layer_shapes(&paper, chart, &scale, Some(pointer)).contains('×');
        let pressable = matches!(
            paper.control_at(pointer, chart, &scale),
            Some(PaperControl::CancelOrder(_))
        );
        assert_eq!(painted, pressable, "at y {}", pointer.y);
        painted_anywhere |= painted;
    }
    assert!(painted_anywhere, "the sweep crossed a ✕ at all");
}

/// The press side is fed a pointer the paint side never sees — the
/// pane nulls `hover_pos` over its own chrome while `latest_pos`
/// survives — so the ✕'s offer must come from the frame's *input*, not
/// from whatever pointer each side happens to hold.
#[test]
fn a_cancel_offered_this_frame_survives_a_paint_with_no_pointer() {
    let mut paper = PaperTrading::new();
    paper.seed(&print(0, 100));
    let (chart, scale) = chart_and_scale(80.0, 120.0);
    assert!(paper.place_resting(Side::Buy, EntryKind::Limit, 90.0));
    let on_row = egui::pos2(chart.right() - TAG_GAP_PX - TAG_BUTTON_PX / 2.0, 300.0);
    paper.handle_chart_input(&cmd_frame(
        chart,
        &scale,
        on_row,
        egui::Modifiers::default(),
        false,
    ));
    assert!(
        layer_shapes(&paper, chart, &scale, None).contains('×'),
        "the paint follows the frame's decision, not its own pointer"
    );
    assert!(matches!(
        paper.control_at(on_row, chart, &scale),
        Some(PaperControl::CancelOrder(_))
    ));

    // Pointer off the row: neither side offers anything.
    paper.handle_chart_input(&cmd_frame(
        chart,
        &scale,
        egui::pos2(on_row.x, 60.0),
        egui::Modifiers::default(),
        false,
    ));
    assert!(!layer_shapes(&paper, chart, &scale, Some(on_row)).contains('×'));
    assert!(paper.control_at(on_row, chart, &scale).is_none());
}

/// A bracket leg's tag rests as a pill, in the order tag's grammar, and
/// opens under the pointer: the whole statement on every leg used to bury
/// the candles beside the axis. At rest an unfilled order's leg keeps its
/// id — two orders' legs are otherwise identical — and its signed points;
/// the price, `on fill` and the ✕ wait for the pointer.
#[test]
fn a_bracket_leg_tag_is_a_pill_until_the_pointer_reaches_it() {
    let mut paper = PaperTrading::new();
    // The capture hook forces every tag open; this test is about the resting pill.
    paper.desk.gesture.order_hover_force = false;
    paper.seed(&print(0, 100));
    paper.desk.ticket.stop_offset_text = "5".to_owned();
    paper.desk.ticket.profit_offset_text = "15".to_owned();
    // A buy limit at 95 (y 250): its stop at 90 (y 300), target at 110 (y 100).
    assert!(paper.place_resting(Side::Buy, EntryKind::Limit, 95.0));
    let id = paper.working_orders()[0].id.0;
    let (chart, scale) = chart_and_scale(80.0, 120.0);
    let frame_at = |paper: &mut PaperTrading, y: f32| {
        paper.handle_chart_input(&cmd_frame(
            chart,
            &scale,
            egui::pos2(400.0, y),
            egui::Modifiers::default(),
            false,
        ));
        layer_shapes(paper, chart, &scale, Some(egui::pos2(400.0, y)))
    };

    let resting = frame_at(&mut paper, 175.0);
    assert!(
        resting.contains(&format!("\"#{id} SL -5 pts × 1\"")),
        "the pill names the order, the leg and what it risks: {resting}"
    );
    assert!(
        resting.contains(&format!("\"#{id} TP +15 pts × 1\"")),
        "{resting}"
    );
    assert!(!resting.contains("on fill"), "the words wait: {resting}");
    // The clear is its own glyph; the `×` inside `pts × 1` is the quantity.
    assert!(!resting.contains("\"×\""), "and no ✕ beside the axis");

    let opened = frame_at(&mut paper, 300.0);
    assert!(
        opened.contains(&format!("#{id} SL -5 pts × 1 · on fill")),
        "reaching for it states the leg whole: {opened}"
    );
    assert!(opened.contains("\"×\""), "…and offers the clear: {opened}");
    assert!(
        opened.contains(&format!("\"#{id} TP +15 pts × 1\"")),
        "only the row under the pointer opens: {opened}"
    );
}

/// A live position's leg needs no id — there is one position — and rests
/// just as small.
#[test]
fn a_position_leg_rests_as_the_leg_and_its_points() {
    let mut paper = PaperTrading::new();
    paper.desk.gesture.order_hover_force = false;
    paper.seed(&print(0, 100));
    paper.desk.ticket.stop_offset_text = "10".to_owned();
    paper.market(Side::Buy);
    paper.on_trade(&print(1, 100));
    let (chart, scale) = chart_and_scale(80.0, 120.0);
    paper.handle_chart_input(&cmd_frame(
        chart,
        &scale,
        egui::pos2(400.0, 175.0),
        egui::Modifiers::default(),
        false,
    ));
    let shapes = layer_shapes(&paper, chart, &scale, Some(egui::pos2(400.0, 175.0)));
    assert!(shapes.contains("\"SL -10 pts × 1\""), "{shapes}");
    assert!(
        !shapes.contains("SL 90"),
        "the price is the chip's: {shapes}"
    );
}

/// The leg's ✕ obeys the order's law: sweep the ✕ column, and at every
/// stop ask the painter whether a ✕ came out and `control_at` whether a
/// press is offered. The target sits against the top edge, where its tag
/// is clamped off its own line and the two rows part company.
#[test]
fn a_leg_offers_its_clear_exactly_while_it_paints_one() {
    let mut paper = PaperTrading::new();
    paper.desk.gesture.order_hover_force = false;
    paper.seed(&print(0, 100));
    paper.desk.ticket.stop_offset_text = "5".to_owned();
    paper.desk.ticket.profit_offset_text = "24.5".to_owned();
    assert!(paper.place_resting(Side::Buy, EntryKind::Limit, 95.0));
    let (chart, scale) = chart_and_scale(80.0, 120.0);
    let x = chart.right() - TAG_GAP_PX - TAG_BUTTON_PX / 2.0;
    let mut cleared = Vec::new();
    for step in -4_i16..=84 {
        let pointer = egui::pos2(x, f32::from(step) * 5.0);
        paper.handle_chart_input(&cmd_frame(
            chart,
            &scale,
            pointer,
            egui::Modifiers::default(),
            false,
        ));
        let painted = layer_shapes(&paper, chart, &scale, Some(pointer)).contains("\"×\"");
        let control = paper.control_at(pointer, chart, &scale);
        let pressable = matches!(
            control,
            Some(PaperControl::CancelOrder(_) | PaperControl::ClearLeg { .. })
        );
        assert_eq!(painted, pressable, "at y {}", pointer.y);
        if let Some(PaperControl::ClearLeg { leg, .. }) = control {
            cleared.push(leg);
        }
    }
    assert!(
        cleared.contains(&Leg::StopLoss),
        "the sweep cleared the stop"
    );
    assert!(
        cleared.contains(&Leg::TakeProfit),
        "and the edge-clamped target"
    );
}

/// A dragged order keeps every field: a trader repricing one is
/// reading the number they are moving, and the pointer is on the line
/// they grabbed, not on the tag.
#[test]
fn a_dragged_order_keeps_its_full_statement() {
    let mut paper = PaperTrading::new();
    paper.seed(&print(0, 100));
    let (chart, scale) = chart_and_scale(80.0, 120.0);
    assert!(paper.place_resting(Side::Buy, EntryKind::Limit, 90.0));
    let id = paper.working_orders()[0].id;
    paper.desk.gesture.drag = PaperDrag::Order(id);
    paper.desk.gesture.drag_price = Some(88.0);
    // The frame decides; the paint reads. The button is still held at the
    // price the order is moving to (y 320 is 88); a frame with it up would
    // let the line go.
    paper.handle_chart_input(&frame(chart, &scale, 320.0, false, true, false));
    let shapes = layer_shapes(&paper, chart, &scale, None);
    assert!(
        shapes.contains(&format!("#{} BUY LMT 1 @ 88", id.0)),
        "the drag reads the price it is moving: {shapes}"
    );
    assert!(
        !shapes.contains('×'),
        "a moving order offers no cancel, as before: {shapes}"
    );
}

/// The capture hooks reach the tab's paper as the launch read them; what
/// the staging decides is `quantick_session::paper`'s, tested there.
#[test]
fn the_capture_hooks_reach_the_tabs_paper() {
    crate::hooks::captured::set_on_this_thread(Some(&[
        ("QUANTICK_PAPER_RULER_TICKS", "3"),
        ("QUANTICK_PAPER_STRATEGY_EDITOR", "1"),
    ]));
    let paper = PaperTrading::new();
    crate::hooks::captured::set_on_this_thread(None);
    assert_eq!(paper.ruler_ticks(), 3);
    assert!(paper.desk.strategy_editor.open);
}

/// The capture hook opens every tag with nobody at the mouse — the
/// pill's open form is otherwise unreachable from a scripted run.
#[test]
fn the_order_hover_hook_opens_the_tag_with_no_pointer() {
    let mut paper = PaperTrading::new();
    paper.seed(&print(0, 100));
    let (chart, scale) = chart_and_scale(80.0, 120.0);
    assert!(paper.place_resting(Side::Buy, EntryKind::Limit, 90.0));
    let id = paper.working_orders()[0].id.0;
    assert!(
        !layer_shapes(&paper, chart, &scale, None).contains(&format!("#{id}")),
        "no hand, no open tag"
    );
    paper.desk.gesture.order_hover_force = true;
    paper.handle_chart_input(&cmd_frame(
        chart,
        &scale,
        egui::pos2(400.0, 60.0),
        egui::Modifiers::default(),
        false,
    ));
    assert!(
        layer_shapes(&paper, chart, &scale, None).contains(&format!("#{id} BUY LMT 1 @ 90")),
        "the hook supplies the hand"
    );
}

/// One hover, two surfaces: the dock row already lifted the chart
/// line, and now it opens the tag too.
#[test]
fn hovering_the_dock_row_opens_the_chart_tag() {
    let mut paper = PaperTrading::new();
    paper.seed(&print(0, 100));
    let (chart, scale) = chart_and_scale(80.0, 120.0);
    assert!(paper.place_resting(Side::Buy, EntryKind::Limit, 90.0));
    let id = paper.working_orders()[0].id;
    paper.desk.gesture.hovered_order = Some(id);
    // The dock draws before the canvas, so the frame that carries the
    // row's hover is the frame the chart reads.
    paper.handle_chart_input(&cmd_frame(
        chart,
        &scale,
        egui::pos2(400.0, 60.0),
        egui::Modifiers::default(),
        false,
    ));
    assert!(
        layer_shapes(&paper, chart, &scale, None).contains(&format!("#{} BUY LMT 1 @ 90", id.0)),
        "the row's hover reaches the chart"
    );
}

/// A band too short to hold a tag is reachable — `split_panes` carves
/// the indicator strips out of the plot with no floor of its own — and
/// `f32::clamp` panics rather than saturating once its bounds cross.
/// Every tag, every ✕ hit-test and the aim's own layout run through
/// this, so the panic would take a live session down.
#[test]
fn a_band_too_short_for_a_tag_survives_the_paint_and_the_press() {
    // The clamp's own table is `quantick_paper::desk`'s; the paint and the
    // press both survive it end to end.
    let mut paper = PaperTrading::new();
    paper.seed(&print(0, 100));
    let sliver = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(800.0, 12.0));
    let scale = PriceScale::from_range(80.0, 120.0, 0.0, 12.0);
    assert!(paper.place_resting(Side::Buy, EntryKind::Limit, 90.0));
    let pointer = egui::pos2(400.0, 6.0);
    paper.handle_chart_input(&cmd_frame(
        sliver,
        &scale,
        pointer,
        egui::Modifiers::default(),
        false,
    ));
    let _ = layer_shapes(&paper, sliver, &scale, Some(pointer));
    let _ = paper.control_at(pointer, sliver, &scale);
    let _ = cmd_preview_layout(sliver, sliver.right(), pointer);
}

// The stored-pick-vs-configured-base precedence now lives in
// `quantick_paper::home::chosen`, tested there beside the documents default.

/// The host's duty when the panel's folder picker retargets the journal:
/// the ledger forgets what it read from the old home. The account's side
/// (journal, toast, files left in place) and the live-file exclusion are
/// tested in `quantick_paper::account::home_tests`.
#[test]
fn switching_the_trades_dir_drops_the_loaded_ledger() {
    let dir_a = crate::scratch::ScratchDir::new("paper-dir-a");
    let dir_b = crate::scratch::ScratchDir::new("paper-dir-b");
    let mut paper = PaperTrading::new();
    paper
        .account
        .redirect_history_dir(dir_a.path().to_path_buf());
    {
        let (state, env) = paper.report_parts();
        state.reload_ledger(&env)
    };
    assert!(paper.report_state().saved_rows_loaded().is_some());

    paper.account.set_trades_dir(dir_b.path().to_path_buf());
    assert!(
        paper.report_state().saved_rows_loaded().is_none(),
        "the ledger re-reads from the new home"
    );
}

/// A trades folder picked through the workspace's paper settings reaches
/// each tab's hosted account, so the loaded ledger forgets the old home. Here
/// and not over the session's test shell: that shell's desk holds the core
/// account, which has no report to tell.
#[test]
fn a_picked_trades_dir_drops_the_loaded_ledger() {
    let (mut app, _commands) = super::bare_canvas::app_with_history(4);
    let dir_a = crate::scratch::ScratchDir::new("picked-dir-a");
    let dir_b = crate::scratch::ScratchDir::new("picked-dir-b");
    let paper = &mut app.active_tab_mut().paper;
    paper
        .account
        .redirect_history_dir(dir_a.path().to_path_buf());
    let (state, env) = paper.report_parts();
    state.reload_ledger(&env);
    assert!(paper.report_state().saved_rows_loaded().is_some());
    let (sender, dialog) = quantick_platform::dialog::PendingDialog::channel();
    sender.send(Some(dir_b.path().to_path_buf())).unwrap();
    app.runtime.workspace.trades_dir_picker().hold((), dialog);
    app.runtime.paper_settings().poll_trades_dir_picker();
    let report = app.active_tab().paper.report_state();
    assert!(
        report.saved_rows_loaded().is_none(),
        "the ledger re-reads from the new home"
    );
}

/// A revealed page must survive the ledger's own lazy first load.
/// `QUANTICK_LEDGER_PAGES` sets the page count during construction,
/// long before the Trades tab is first drawn; the load that tab
/// triggers used to reset it, so the hook reached page one and the
/// state it exists to photograph was unreachable.
#[test]
fn a_revealed_page_survives_the_ledgers_lazy_first_load() {
    let dir = crate::scratch::ScratchDir::new("paper-pages-test");
    let mut paper = PaperTrading::new();
    paper.account.redirect_history_dir(dir.path().to_path_buf());
    paper.set_symbol("PAGEX");

    paper.report_state_mut().autostart_ledger_pages(3);
    assert_eq!(paper.report_state().revealed_pages(), 3);
    // What the first `draw_trades_tab` does before painting a row.
    assert!(paper.report_state().saved_rows_loaded().is_none());
    {
        let (state, env) = paper.report_parts();
        state.reload_ledger(&env)
    };
    assert_eq!(
        paper.report_state().revealed_pages(),
        3,
        "the lazy load must not retire the hook's page count"
    );
    // And what every tab does on every drain: sync the journal to its
    // symbol. This runs on the frame, so it must not retire the page
    // either — the hook set it before the feed had a symbol at all.
    paper.set_symbol("PAGEY");
    assert_eq!(
        paper.report_state().revealed_pages(),
        3,
        "the per-frame symbol sync must not retire the page"
    );

    // A *scope* change is the one thing that does reset it: a deep
    // page cannot survive a list it was never counted against.
    {
        let (state, env) = paper.report_parts();
        state.rescope_ledger(&env)
    };
    assert_eq!(paper.report_state().revealed_pages(), 1);
}

#[test]
fn a_close_refreshes_an_open_report_by_itself() {
    let utc = TzOffset::new(0);
    let mut paper = PaperTrading::new();
    paper.set_symbol("FRESH");
    {
        let (state, env) = paper.report_parts();
        state.open(&env)
    };
    paper
        .report_state_mut()
        .ensure_report_view(utc, quantick_paper::pnl::PnlReader::plain());
    assert!(
        paper.report_state().view_rows().expect("view").is_empty(),
        "nothing saved yet"
    );

    paper.seed(&print(0, 100));
    paper.market(Side::Buy);
    paper.on_trade(&print(1, 100));
    let events = paper.account.dispatch(Command::ClosePosition);
    paper.account.handle_events(events);
    paper.on_trade(&print(2, 105));

    paper
        .report_state_mut()
        .ensure_report_view(utc, quantick_paper::pnl::PnlReader::plain());
    let view = paper.report_state().view_rows().expect("refreshed");
    assert_eq!(
        view.len(),
        1,
        "the close re-read the journal without a manual refresh"
    );
}

#[test]
fn default_cmd_trading_does_not_arm_a_sell_with_ctrl() {
    let mut paper = PaperTrading::new();
    paper.seed(&print(0, 100));
    let (chart, scale) = chart_and_scale(80.0, 120.0);
    paper.handle_chart_input(&cmd_frame(
        chart,
        &scale,
        egui::pos2(400.0, 100.0),
        egui::Modifiers::CTRL | egui::Modifiers::COMMAND,
        false,
    ));
    assert!(paper.desk.gesture.cmd_preview.is_none());
}

/// The account calls the window tests arrange through; spelled
/// `.account.x()` at each of ~60 call sites, rustfmt wraps them into more
/// lines than these forwarders cost.
impl PaperTrading {
    pub(crate) fn report_state(&self) -> &crate::paper_report::ReportState {
        &self.account().report
    }

    pub(crate) fn report_state_mut(&mut self) -> &mut crate::paper_report::ReportState {
        &mut self.account_mut().report
    }

    pub(crate) fn redirect_history_dir(&mut self, dir: std::path::PathBuf) {
        self.account_mut().redirect_history_dir(dir);
    }

    pub(crate) fn apply_sim_command_for_tests(&mut self, command: Command) {
        let account = self.account_mut();
        let events = account.dispatch(command);
        account.handle_events(events);
        account.follow_journal();
    }

    pub(crate) fn close_button_label(&self) -> Option<String> {
        self.account().close_button_label()
    }

    pub(crate) fn ready(&self) -> bool {
        self.account().ready()
    }

    /// Arm the ticket's click as its Buy/Sell button does, for the window
    /// tests that press the chart with a ticket armed.
    pub(crate) fn arm_for_tests(&mut self, side: Side, kind: EntryKind) {
        self.desk.armed = Some(ArmedPlacement { side, kind });
    }
}
