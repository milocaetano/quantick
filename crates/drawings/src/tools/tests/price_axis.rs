use super::*;

#[test]
fn horizontal_line_is_selectable_from_anywhere_on_its_stroke() {
    let chart = PxRect::from_min_max(pos2(0.0, 0.0), pos2(500.0, 300.0));
    let line = tool("horizontal-line");
    let scale = PriceScale::from_range(0.0, 300.0, 0.0, 300.0);
    let payload = line.default_payload();
    let points = [pos2(100.0, 120.0)];
    let anchors = anchors_for(&points, &scale);
    let ctxt = DrawContext {
        appearance: quantick_appearance::ResolvedTheme::bundled_dark(),
        payload: payload.as_ref(),
        anchors: &anchors,
        scale: &scale,
        px_per_bar: 20.0,
        unit: ValueUnit::Price,
        primary_band: true,
        style: DrawingStyle::default(),
        selected: false,
        halo: false,
        content_editing: false,
        text: &crate::UNMEASURED,
    };
    assert!(line.hit_test(chart, &points, pos2(450.0, 123.0), 5.0, &ctxt));
}

#[test]
fn only_the_tools_that_name_a_price_ask_the_axis_to_say_it() {
    const DECLARING: [&str; 2] = ["horizontal-line", "horizontal-ray"];
    for tool in DRAWING_TOOLS {
        let (points, _) = tool.test_geometry();
        let levels = tool.axis_levels(AXIS_TEST_RECT, &points);
        if DECLARING.contains(&tool.id()) {
            assert_eq!(
                levels.as_slice(),
                &[points[0].y],
                "{} is one price and the axis says which",
                tool.id()
            );
        } else {
            assert!(
                levels.is_empty(),
                "{} crosses prices without naming one, so it tags nothing",
                tool.id()
            );
        }
    }
}

/// A level moves with the object: the tag is read off the *projected*
/// points, so the same anchor at another zoom or scroll tags where the
/// line actually is rather than where it was placed.
#[test]
fn a_declared_level_follows_the_object_that_declared_it() {
    let tool = DrawingTool::by_id("horizontal-line").expect("a registered tool");
    assert_eq!(
        tool.axis_levels(AXIS_TEST_RECT, &[pos2(10.0, 40.0)])
            .as_slice(),
        &[40.0]
    );
    assert_eq!(
        tool.axis_levels(AXIS_TEST_RECT, &[pos2(10.0, 175.5)])
            .as_slice(),
        &[175.5],
        "the projection moved and the tag went with it"
    );
    assert!(
        tool.axis_levels(AXIS_TEST_RECT, &[]).is_empty(),
        "a draft with no anchor yet declares nothing"
    );
    assert!(
        tool.axis_levels(AXIS_TEST_RECT, &[pos2(10.0, f32::NAN)])
            .is_empty(),
        "and a level that is not a position is not one the axis can write"
    );
}

/// A tool may not tag a level it is not drawing.
///
/// The horizontal ray runs from its anchor to the right edge, so an
/// anchor panned past that edge leaves no stroke at all — and a chip on
/// the gutter would then be the axis marking a level whose line is gone.
/// Its twin, the horizontal line, spans the whole width from any anchor
/// and so is never in that position.
#[test]
fn a_ray_panned_off_the_canvas_stops_claiming_the_axis() {
    let ray = DrawingTool::by_id("horizontal-ray").expect("a registered tool");
    let line = DrawingTool::by_id("horizontal-line").expect("a registered tool");
    let on = [pos2(100.0, 200.0)];
    let past = [pos2(AXIS_TEST_RECT.right() + 40.0, 200.0)];
    assert_eq!(ray.axis_levels(AXIS_TEST_RECT, &on).as_slice(), &[200.0]);
    assert!(
        ray.axis_levels(AXIS_TEST_RECT, &past).is_empty(),
        "no stroke on the canvas, so nothing on the gutter"
    );
    assert_eq!(
        line.axis_levels(AXIS_TEST_RECT, &past).as_slice(),
        &[200.0],
        "a horizontal line is drawn edge to edge wherever its anchor sits"
    );
}

/// The port docks: a tool the axis has never heard of gets its level
/// tagged by declaring one, with no edit to the axis, the pane or this
/// registry's other members.
#[test]
fn a_new_tool_reaches_the_price_axis_by_declaring_a_level() {
    /// A fake tool that is two prices — the shape the next declaring tool
    /// will most likely have, and one no shipped tool has yet.
    struct BandTool;
    impl MarkTool for BandTool {
        fn id(&self) -> &'static str {
            "band"
        }
        fn name(&self) -> &'static str {
            "Band"
        }
        fn settings_title(&self) -> &'static str {
            "Band settings"
        }
        fn icon(&self) -> &'static str {
            "B"
        }
        fn hover_text(&self) -> &'static str {
            "A fake tool that names two prices"
        }
        fn required_points(&self) -> usize {
            2
        }
        fn axis_levels(&self, _chart_rect: PxRect, points: &[Px]) -> AxisLevels {
            points.iter().map(|point| point.y).collect()
        }
        fn paint(
            &self,
            _painter: &mut MarkScene,
            _chart_rect: PxRect,
            _style: DrawingStyle,
            _points: &[Px],
            _ctxt: &DrawContext<'_>,
        ) {
        }
        fn hit_test(
            &self,
            _chart_rect: PxRect,
            _points: &[Px],
            _position: Px,
            _radius_px: f32,
            _ctxt: &DrawContext<'_>,
        ) -> bool {
            false
        }
        #[cfg(test)]
        fn test_geometry(&self) -> (Vec<Px>, Px) {
            (vec![pos2(10.0, 30.0), pos2(90.0, 70.0)], pos2(50.0, 30.0))
        }
    }
    static BAND: BandTool = BandTool;
    let tool = DrawingTool(&BAND);
    let (points, _) = tool.test_geometry();
    assert_eq!(
        tool.axis_levels(AXIS_TEST_RECT, &points).as_slice(),
        &[30.0, 70.0],
        "both of its prices, in the order it declared them"
    );
}
