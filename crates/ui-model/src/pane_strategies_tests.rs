use super::*;
use quantick_drawings::{ChartPoint, DRAWING_TOOLS, RECTANGLE_TOOL_ID};
use quantick_engine::Side;
use quantick_strategy::anchors::{AlarmMark, AnchoredInstance};
use quantick_strategy::{
    ArmedStrategy, BreakPolicy, Execution, ForceParams, ForceTrigger, Rearm, StrategyParams,
};
use rust_decimal::Decimal;

/// A sell rectangle over bars 0 … 30 at sell-zone prices, and an armed
/// 3-bar force strategy riding it.
pub(crate) fn armed_rectangle() -> (Drawings<DrawingTool>, AnchoredInstance<DrawingId>) {
    let rectangle = DRAWING_TOOLS
        .into_iter()
        .find(|tool| tool.id() == RECTANGLE_TOOL_ID)
        .expect("the rectangle tool is registered");
    let mut drawings = Drawings::default();
    drawings.place(rectangle, ChartPoint::at_time(0.0, 180_300.0, None));
    drawings.place(rectangle, ChartPoint::at_time(30.0, 180_430.0, None));
    let params = StrategyParams {
        side: Side::Sell,
        quantity: Decimal::ONE,
        tp_mult: Decimal::ONE,
        sl_mult: Decimal::ONE,
        rearm: Rearm::Auto,
        on_break: BreakPolicy::Ignore,
        execution: Execution::Paper,
        bracket: None,
    };
    let force = ForceTrigger::new(ForceParams {
        window: 3,
        min_factor: Decimal::new(15, 1),
        max_factor: Decimal::new(25, 1),
        min_range: Decimal::ZERO,
    });
    let instance = AnchoredInstance {
        drawing: drawings.items()[0].id,
        preset: "SellGainAlarm".to_owned(),
        spec: quantick_strategy::presets::StoredPreset::starting_point(Side::Sell),
        armed: ArmedStrategy::new(params, Box::new(force)),
        alarm: None,
        cue: Cue::default(),
        mark: AlarmMark::Quiet,
    };
    (drawings, instance)
}

/// A bar with a one-point shadow either side of its body.
fn zone_bar(open: i64, close: i64) -> quantick_engine::Bar {
    let (open, close) = (Decimal::from(open), Decimal::from(close));
    quantick_engine::Bar {
        open_time: 0,
        close_time: 0,
        open,
        high: open.max(close) + Decimal::ONE,
        low: open.min(close) - Decimal::ONE,
        close,
        buy_volume: Decimal::ONE,
        sell_volume: Decimal::ONE,
        trade_count: 2,
    }
}

/// The region's own state is the one clause, in the words that carry the
/// way out — never beside the kernel's "region not active", which is true
/// of a span and false of a band that is merely hidden.
#[test]
fn the_regions_own_state_wins_the_badge() {
    type Mark = fn(&mut quantick_drawings::Drawing<DrawingTool>);
    let shown: Mark = |_| {};
    let hidden: Mark = |drawing| drawing.hidden = true;
    let foreign: Mark = |drawing| drawing.foreign_market = true;
    let rows: [(&str, Mark, bool, usize, &str); 5] = [
        ("hidden", hidden, false, 0, "region hidden — paused"),
        ("all hidden", shown, true, 0, "region hidden — paused"),
        (
            "foreign",
            foreign,
            false,
            0,
            "region on another market — paused",
        ),
        ("ended", shown, false, 31, "region ended — stretch it right"),
        ("covering", shown, false, 0, "· waiting for bars 0/3"),
    ];
    for (row, mark, all_hidden, closed_slots, clause) in rows {
        let (mut drawings, instance) = armed_rectangle();
        mark(&mut drawings.items_mut()[0]);
        let badge = badge_text(&instance, 1, &drawings.items()[0], all_hidden, closed_slots);
        assert!(badge.contains(clause), "{row}: {badge}");
        assert!(!badge.contains("region not active"), "{row}: {badge}");
    }
}

/// The badge answers about the bar in front of the trader. A gate that
/// refused this bar stands alone; once the ruler refuses a later bar
/// outright (no signal, so no gate records anything), its reading leads
/// and the standing refusal rides behind, marked as past.
#[test]
fn a_fresh_refusal_stands_alone_and_an_older_one_rides_behind_the_ruler() {
    let (drawings, mut instance) = armed_rectangle();
    let region = quantick_strategy::Region::new(Decimal::from(180_300), Decimal::from(180_430));
    let close = |instance: &mut AnchoredInstance<DrawingId>, bar| {
        let signals = instance.armed.on_closed_bar(&bar, &region, true, true);
        assert!(signals.is_empty());
    };
    // Two quiet bars warm the window, then a force bar whose body sits
    // entirely below the zone: the region gate refuses it by name.
    for bar in [zone_bar(180_200, 180_170), zone_bar(180_170, 180_140)] {
        close(&mut instance, bar);
    }
    close(&mut instance, zone_bar(180_140, 180_080));
    let badge = |instance: &AnchoredInstance<DrawingId>| {
        badge_text(instance, 1, &drawings.items()[0], false, 0)
    };
    let fresh = badge(&instance);
    assert!(
        fresh.ends_with(" · the body never cut the region"),
        "{fresh}"
    );
    assert!(
        !fresh.contains("quiet"),
        "the fresh refusal stands alone: {fresh}"
    );
    close(&mut instance, zone_bar(180_080, 180_075));
    let badge = badge(&instance);
    let ruler = badge.find("quiet").expect(&badge);
    let stale = badge.find("last held:").expect(&badge);
    assert!(
        ruler < stale,
        "this bar leads, the older refusal rides behind: {badge}"
    );
    assert!(badge.contains('×'), "the ruler's number: {badge}");
}

/// A band that visibly runs back to the chart's left edge is a region the
/// strategy seat reads as active there too, as `extend_right` is forward.
#[test]
fn extend_left_makes_the_region_active_before_its_left_anchor() {
    let rectangle = DrawingTool::by_id(RECTANGLE_TOOL_ID).expect("registered");
    let mut drawings = Drawings::default();
    drawings.place(rectangle, ChartPoint::at_time(5.0, 100.0, None));
    drawings.place(rectangle, ChartPoint::at_time(8.0, 110.0, None));
    let id = drawings.items()[0].id;
    let active = |drawings: &Drawings<DrawingTool>| {
        drawing_region(drawings, id, 2)
            .expect("the region is testable")
            .1
    };
    assert!(
        !active(&drawings),
        "before the left anchor the region waits"
    );
    drawings.items_mut()[0]
        .payload
        .as_any_mut()
        .downcast_mut::<quantick_drawings::RectanglePayload>()
        .expect("a rectangle carries a rectangle payload")
        .extend_left = true;
    assert!(active(&drawings), "extended left, it is active there");
}

/// The badge sits on a whisper of the canvas, lifted off the drawing's
/// top-left corner, its words padded 3 x 2 and inked by what the bot is
/// doing: an armed one in the accent.
#[test]
fn the_badge_lifts_off_the_drawings_top_left_corner() {
    use quantick_appearance::scene::testkit::{FixedMeasure, assert_golden};
    let (drawings, instance) = armed_rectangle();
    let drawing = &drawings.items()[0];
    let theme = ResolvedTheme::bundled_dark();
    let hex = |rgba: quantick_appearance::PremultipliedRgba| {
        let [r, g, b, a] = rgba.to_array();
        format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
    };
    let text = badge_text(&instance, 1, drawing, false, 0);
    #[allow(clippy::cast_precision_loss)]
    let right = 105.0 + text.chars().count() as f32 * 5.5;
    let ground = hex(theme.color(Token::Canvas).gamma_multiply(0.85));
    let accent = hex(theme.color(Token::Accent));
    // The corner of (100, 200) and (300, 150) is (100, 150); the label is
    // 11 points tall, its ground 15.
    assert_golden(
        &badge_scene(
            (&instance, 1),
            drawing,
            &[[100.0, 200.0], [300.0, 150.0]],
            (false, 0),
            theme,
            &FixedMeasure,
        ),
        &[
            &format!("rect 99,132 {right},147 r3 {ground}"),
            &format!("text {text:?} 102,134 TopLeft ChartLabel@11 {accent}"),
        ],
    );
    assert!(
        badge_scene(
            (&instance, 1),
            drawing,
            &[],
            (false, 0),
            theme,
            &FixedMeasure
        )
        .is_empty(),
        "no anchor on screen, no badge"
    );
}
