use super::*;

/// The shaping port is opt-in: it changed nothing for a tool that did not
/// ask for it. Only the two whose third anchor gives a shape its
/// thickness — and which are therefore the two that can collapse into a
/// line — move the pointer at all.
#[test]
fn the_shaping_port_defaults_to_the_pointer_the_trader_is_holding() {
    let placed = [pos2(10.0, 10.0), pos2(110.0, 60.0)];
    // Exactly on the line between the two anchors: the collapsed case,
    // where a tool that shapes has to move and one that does not must not.
    let cursor = pos2(60.0, 35.0);
    let mut shaping: Vec<&'static str> = DRAWING_TOOLS
        .into_iter()
        .filter(|tool| tool.pending_anchor(&placed, cursor, Constrain::Free) != cursor)
        .map(DrawingTool::id)
        .collect();
    shaping.sort_unstable();
    assert_eq!(shaping, vec!["parallel-channel", "triangle"]);
}

/// Which tools Shift means something to, named exactly. Everything else
/// answers with the pointer, so a trader holding the modifier out of
/// habit on some other tool gets no surprise — and a tool that *should*
/// answer to it fails here until it is listed.
#[test]
fn shift_reaches_exactly_the_tools_with_an_angle_to_hold() {
    // One anchor down: the far end of a line, which is the step the
    // modifier is about for every tool that has one.
    let placed = [pos2(10.0, 10.0)];
    let cursor = pos2(110.0, 60.0);
    let mut levelled: Vec<&'static str> = DRAWING_TOOLS
        .into_iter()
        .filter(|tool| tool.pending_anchor(&placed, cursor, Constrain::Level) != cursor)
        .map(DrawingTool::id)
        .collect();
    levelled.sort_unstable();
    assert_eq!(levelled, vec!["measure", "parallel-channel", "trend-line"]);
}

/// The host skips the shaping port for a freehand draft, and the reason
/// is runtime: a pencil stroke holds hundreds of anchors, and projecting
/// every one of them up to three times a frame just to consult the port
/// would cost far more than the gesture is worth — see
/// `ChartPane::shaped_placement`.
///
/// That skip is only sound while no freehand tool actually wants its
/// anchors shaped; otherwise the host would be ignoring a tool that
/// asked, in silence. This is the test that holds the two facts together,
/// so a pencil that one day wants shaping fails here instead of being
/// quietly disobeyed.
#[test]
fn no_freehand_tool_asks_to_shape_its_anchors() {
    let placed = [pos2(10.0, 10.0), pos2(110.0, 60.0)];
    let cursor = pos2(60.0, 35.0);
    for tool in DRAWING_TOOLS.into_iter().filter(|tool| tool.freehand()) {
        assert_eq!(
            tool.pending_anchor(&placed, cursor, Constrain::Free),
            cursor,
            "{} is freehand, and the host does not consult the port for one",
            tool.id()
        );
    }
}

/// The shared half of the port: push off the line, keep the position
/// along it.
#[test]
fn off_line_by_moves_across_the_line_and_never_along_it() {
    let start = pos2(0.0, 0.0);
    let end = pos2(100.0, 0.0);
    let pushed = off_line_by(start, end, pos2(40.0, 1.0), 10.0);
    assert!(
        (pushed.x - 40.0).abs() < 1e-3,
        "kept its place along the line"
    );
    assert!((pushed.y - 10.0).abs() < 1e-3, "stands the floor off it");
    let clear = pos2(40.0, -25.0);
    assert_eq!(
        off_line_by(start, end, clear, 10.0),
        clear,
        "a point already clear is untouched"
    );
}

/// A "line" whose ends are one point has no direction of its own. It gets
/// the vertical, which is the axis a chart measures in — the alternative
/// is a NaN anchor, which is an object that can never be drawn or deleted.
#[test]
fn a_line_of_no_length_still_pushes_off_itself() {
    let point = pos2(50.0, 50.0);
    let pushed = off_line_by(point, point, point, 10.0);
    assert!(pushed.is_finite());
    assert!((pushed.y - 60.0).abs() < 1e-3, "pushed along the vertical");
}

/// A price-only tool started over an indicator band still lands on the
/// candles' price axis: profile rows are prices, and a profile hanging
/// off a CVD axis would read its rows as CVD values.
#[test]
fn a_price_only_tool_lands_on_the_price_band_wherever_it_started() {
    let mut drawings = Drawings::default();
    let frvp = tool("fixed-range-profile");
    let band = DrawingBand::Indicator(PaneKey {
        kind: "native.cvd".into(),
        ordinal: 0,
    });
    drawings.place_on(frvp, &band, ChartPoint::at(1.0, 5.0));
    drawings.place_on(frvp, &band, ChartPoint::at(4.0, 9.0));
    assert_eq!(drawings.items()[0].band, DrawingBand::Price);
}

#[test]
fn horizontal_line_completes_with_one_point() {
    let mut drawings = Drawings::default();
    assert!(drawings.place(tool("horizontal-line"), ChartPoint::at(3.0, 100.0)));
}

#[test]
fn channel_needs_three_points() {
    let mut drawings = Drawings::default();
    let channel = tool("parallel-channel");
    for bar in [1.0, 2.0] {
        assert!(!drawings.place(channel, ChartPoint::at(bar, 1.0)));
    }
    assert!(drawings.place(channel, ChartPoint::at(3.0, 1.0)));
}

/// A mark is one click, born in the colour of the side it means; the arrow
/// beside it stays a two-anchor vector.
#[test]
fn a_mark_is_one_click_in_its_sides_colour_and_the_arrow_is_still_two() {
    for (id, colour) in [
        ("arrow-mark-up", crate::palette::BUY),
        ("arrow-mark-down", crate::palette::SELL),
    ] {
        assert_eq!(tool(id).required_points(), 1, "{id}");
        assert_eq!(tool(id).default_style().color, colour, "{id}");
        let mut drawings = Drawings::default();
        drawings.place(tool(id), ChartPoint::at(1.0, 100.0));
        assert_eq!(tool(id).glyph_size(&drawings.items()[0]).unwrap().px, 24.0);
    }
    assert_eq!(tool("arrow").required_points(), 2);
}

#[test]
fn backspace_steps_back_one_draft_anchor_at_a_time() {
    let mut drawings = Drawings::default();
    let channel = tool("parallel-channel");
    for bar in [1.0, 2.0] {
        drawings.place(channel, ChartPoint::at(bar, 1.0));
    }
    assert_eq!(drawings.draft_len(), 2);

    drawings.remove_last_draft_anchor();
    assert_eq!(drawings.draft_len(), 1);
    drawings.remove_last_draft_anchor();
    assert!(
        drawings.draft().is_none(),
        "dropping the only anchor cancels the draft"
    );
}

#[test]
fn rectangle_interior_hit_tests_only_while_the_fill_is_visible() {
    let chart = PxRect::from_min_max(pos2(0.0, 0.0), pos2(500.0, 300.0));
    let rectangle = tool("rectangle");
    let scale = PriceScale::from_range(0.0, 300.0, 0.0, 300.0);
    let payload = rectangle.default_payload();
    let points = [pos2(100.0, 100.0), pos2(200.0, 200.0)];
    let anchors = anchors_for(&points, &scale);
    let center = pos2(150.0, 150.0);
    let border = pos2(100.0, 150.0);

    let filled = DrawContext {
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
    assert!(rectangle.hit_test(chart, &points, center, 5.0, &filled));

    let outline_only = DrawContext {
        appearance: quantick_appearance::ResolvedTheme::bundled_dark(),
        style: DrawingStyle {
            fill_alpha: 0,
            ..DrawingStyle::default()
        },
        ..filled
    };
    assert!(
        !rectangle.hit_test(chart, &points, center, 5.0, &outline_only),
        "with no visible fill the interior belongs to the chart"
    );
    assert!(
        rectangle.hit_test(chart, &points, border, 5.0, &outline_only),
        "the border stays selectable without a fill"
    );
}

#[test]
fn selection_preserves_the_drawing_color_and_adds_white_handles() {
    let chart = PxRect::from_min_max(pos2(0.0, 0.0), pos2(500.0, 300.0));
    let color = PremultipliedRgba::from_rgb(0xFF, 0x9F, 0x43);
    let style = DrawingStyle {
        color,
        ..DrawingStyle::default()
    };
    let line = tool("horizontal-line");
    let scale = PriceScale::from_range(0.0, 300.0, 0.0, 300.0);
    let payload = line.default_payload();
    let anchors = [ChartPoint::at(0.0, scale.price_at(120.0))];
    let mut scene = MarkScene::default();
    {
        let ctxt = DrawContext {
            appearance: quantick_appearance::ResolvedTheme::bundled_dark(),
            payload: payload.as_ref(),
            anchors: &anchors,
            scale: &scale,
            px_per_bar: 20.0,
            unit: ValueUnit::Price,
            primary_band: true,
            style,
            selected: true,
            halo: false,
            content_editing: false,
            text: &crate::UNMEASURED,
        };
        line.paint(&mut scene, chart, style, &[pos2(100.0, 120.0)], &ctxt, true);
    }

    let mut kept_color = false;
    let mut ring_handle = false;
    for shape in &scene.shapes {
        match shape {
            MarkShape::Line { stroke, .. } => {
                kept_color |= stroke.color == color;
            }
            MarkShape::Circle { fill, .. } => {
                ring_handle |= *fill == SELECTED_ANCHOR_FILL;
            }
            _ => {}
        }
    }
    assert!(
        kept_color,
        "selection must keep painting the configured colour"
    );
    assert!(ring_handle, "selection must add ring anchor handles");
}

/// A re-cut used to throw the whole store away, draft included. Nothing is
/// thrown away now, and a half-placed object is no exception: its first
/// anchor moves onto the new bars like any other, so the trader finishes
/// the shape they started rather than starting over.
#[test]
fn reanchoring_carries_an_unfinished_draft_too() {
    let mut drawings = Drawings::default();
    assert!(!drawings.place(
        tool("rectangle"),
        ChartPoint::at_time(6.0, 100.0, Some(1_700_000_006_000))
    ));

    drawings.reanchor(10, 5, i64::MAX, halved);

    let draft = drawings.draft().expect("the draft survives the re-cut");
    assert_eq!(draft.points[0].bar, 3.0);
    assert_eq!(draft.points[0].time_ms, Some(1_700_000_006_000));
}

/// The handle port with a second implementation on it — one implementer
/// never proves a trait is a port. This fake's handle is nowhere near its
/// anchor, so every host path that must go through the tool shows up:
/// what gets painted, what can be grabbed, and what a grab does.
#[test]
fn a_tool_may_own_its_handles_and_the_host_paints_hits_and_drags_them() {
    /// One anchor, one handle floating a fixed distance above it.
    struct PivotTool;
    const PIVOT_HANDLE_OFFSET_PX: f32 = 20.0;
    impl MarkTool for PivotTool {
        fn id(&self) -> &'static str {
            "pivot"
        }
        fn name(&self) -> &'static str {
            "Pivot"
        }
        fn settings_title(&self) -> &'static str {
            "Pivot settings"
        }
        fn icon(&self) -> &'static str {
            "P"
        }
        fn hover_text(&self) -> &'static str {
            "A fake tool whose handle is not its anchor"
        }
        fn required_points(&self) -> usize {
            1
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
        fn handles(
            &self,
            _chart_rect: PxRect,
            points: &[Px],
            _ctxt: &DrawContext<'_>,
        ) -> Option<Handles> {
            Some(Handles::from_slice(&[
                points[0] - vec2(0.0, PIVOT_HANDLE_OFFSET_PX)
            ]))
        }
        fn drag_handle(
            &self,
            _chart_rect: PxRect,
            _points: &[Px],
            _handle: usize,
            to: Px,
            _ctxt: &DrawContext<'_>,
            _constrain: Constrain,
        ) -> Option<Handles> {
            Some(Handles::from_slice(&[
                to + vec2(0.0, PIVOT_HANDLE_OFFSET_PX)
            ]))
        }
        #[cfg(test)]
        fn test_geometry(&self) -> (Vec<Px>, Px) {
            (vec![pos2(50.0, 50.0)], pos2(50.0, 30.0))
        }
    }
    static PIVOT: PivotTool = PivotTool;
    let tool = DrawingTool(&PIVOT);

    let chart = PxRect::from_min_max(pos2(0.0, 0.0), pos2(200.0, 200.0));
    let scale = PriceScale::from_range(0.0, 200.0, 0.0, 200.0);
    let points = vec![pos2(50.0, 50.0)];
    let anchors = anchors_for(&points, &scale);
    let payload = tool.default_payload();
    let ctxt = DrawContext {
        appearance: quantick_appearance::ResolvedTheme::bundled_dark(),
        payload: payload.as_ref(),
        anchors: &anchors,
        scale: &scale,
        px_per_bar: 20.0,
        unit: ValueUnit::Price,
        primary_band: true,
        style: DrawingStyle::default(),
        selected: true,
        halo: false,
        content_editing: false,
        text: &crate::UNMEASURED,
    };
    let handle = pos2(50.0, 30.0);
    assert_eq!(tool.handles(chart, &points, &ctxt).as_slice(), &[handle]);
    assert!(
        tool.hit_test(chart, &points, handle, 4.0, &ctxt),
        "the declared handle is what the trader grabs"
    );
    assert!(
        !tool.hit_test(chart, &points, points[0], 4.0, &ctxt),
        "the anchor is not a grab point unless the tool says so"
    );
    assert_eq!(
        tool.drag_handle(chart, &points, 0, pos2(80.0, 10.0), &ctxt, Constrain::Free)
            .expect("the tool owns the drag")
            .as_slice(),
        &[pos2(80.0, 30.0)],
        "the tool decides which anchors a handle moves"
    );

    let mut scene = MarkScene::default();
    tool.paint(
        &mut scene,
        chart,
        DrawingStyle::default(),
        &points,
        &ctxt,
        true,
    );
    let rings: Vec<Px> = scene
        .shapes
        .iter()
        .filter_map(|shape| match shape {
            MarkShape::Circle { center, fill, .. } if *fill == SELECTED_ANCHOR_FILL => {
                Some(*center)
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        rings,
        vec![handle],
        "the ring the trader sees is the point they can grab, not the anchor"
    );
}

/// The handle port is additive: a tool that does not declare handles is
/// grabbed by its raw anchors, exactly as before the port existed. Only
/// the channel opts out, and it opts out on purpose.
#[test]
fn a_tool_that_declares_no_handles_is_still_grabbed_by_its_anchors() {
    let chart = PxRect::from_min_max(pos2(0.0, 0.0), pos2(500.0, 300.0));
    let scale = PriceScale::from_range(0.0, 300.0, 0.0, 300.0);
    for drawing_tool in DRAWING_TOOLS {
        let (points, _) = drawing_tool.test_geometry();
        let payload = drawing_tool.default_payload();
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
            selected: true,
            halo: false,
            content_editing: false,
            text: &crate::UNMEASURED,
        };
        let handles = drawing_tool.handles(chart, &points, &ctxt);
        if drawing_tool.id() == "parallel-channel" {
            assert_eq!(
                handles.len(),
                6,
                "the channel adds a corner and a centre per rail"
            );
            continue;
        }
        if drawing_tool.id() == "fixed-range-profile" {
            // The profile opts out too: its anchors' prices are not data
            // (the extent comes from the profile), so the grab points
            // ride the drawn object — anchor x's, visible-extent middle.
            assert_eq!(handles.len(), 2);
            assert_eq!(
                handles.iter().map(|handle| handle.x).collect::<Vec<_>>(),
                points.iter().map(|point| point.x).collect::<Vec<_>>(),
                "profile handles keep their anchors' x"
            );
            continue;
        }
        if drawing_tool.id() == "rectangle" {
            assert_eq!(handles.len(), 4, "a rectangle exposes all four corners");
            assert!(
                drawing_tool
                    .drag_handle(chart, &points, 0, pos2(1.0, 1.0), &ctxt, Constrain::Free)
                    .is_some(),
                "the rectangle owns its four-corner resize gesture"
            );
            continue;
        }
        if drawing_tool.id().ends_with("-position") {
            assert_eq!(
                handles.len(),
                4,
                "a position's entry line ends and its two leg corners"
            );
            continue;
        }
        if drawing_tool.id() == "brush" {
            // The one tool that answers "none", on purpose: a ring on
            // every captured point is a cloud nobody can aim at, over a
            // shape whose individual points mean nothing.
            assert!(
                handles.is_empty(),
                "a scribble is moved whole, never point by point"
            );
            continue;
        }
        assert_eq!(
            handles.as_slice(),
            points.as_slice(),
            "{} must keep being grabbed by its anchors",
            drawing_tool.id()
        );
        assert!(
            drawing_tool
                .drag_handle(chart, &points, 0, pos2(1.0, 1.0), &ctxt, Constrain::Free)
                .is_none(),
            "{} leaves the drag to the host",
            drawing_tool.id()
        );
    }
}
