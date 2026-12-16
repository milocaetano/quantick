use super::*;

/// The complaint this closes, in one flow: configure a Fib once, say
/// "like this from now on", and the next one opens that way — colours,
/// levels and all — while the ones already drawn stay exactly as they
/// are. Then reset, and the tool opens the way it did out of the box.
#[test]
fn a_saved_default_shapes_the_next_object_and_never_the_ones_already_drawn() {
    use super::super::fib::{FibPayload, LabelMode};

    let mut host = MemoryPresetHost::default();
    let fib = tool("fib-retracement");
    let factory_levels = {
        let payload = fib.default_payload();
        payload
            .as_any()
            .downcast_ref::<FibPayload>()
            .expect("fib payload")
            .levels
            .len()
    };

    // One object, configured by hand the way a trader would: fewer
    // levels, one of them in its own colour, ratios read as ratios.
    let mut drawings = Drawings::default();
    assert!(!drawings.place(fib, ChartPoint::at(1.0, 100.0)));
    assert!(drawings.place(fib, ChartPoint::at(9.0, 200.0)));
    let mine = DrawingStyle {
        color: PremultipliedRgba::from_rgb(0x20, 0xC0, 0x80),
        width_px: 2.5,
        fill_alpha: 30,
    };
    {
        let drawing = drawings.selected_mut().expect("placement selects");
        drawing.style = mine;
        let payload = drawing
            .payload
            .as_any_mut()
            .downcast_mut::<FibPayload>()
            .expect("fib payload");
        payload.levels.truncate(3);
        payload.levels[1].color = Some([0xFF, 0x00, 0x88]);
        payload.label_mode = LabelMode::RatioPrice;
    }
    PresetContext::new(&mut host, ChartSurface::Paper.into())
        .save_tool_default(&drawings.items()[0].clone());

    // The next one opens configured, with no name invented for it.
    let fresh = PresetContext::new(&host, ChartSurface::Paper.into()).new_drawing(fib);
    assert_eq!(fresh.style, mine, "the look travels with the configuration");
    let fresh_fib = fresh
        .payload
        .as_any()
        .downcast_ref::<FibPayload>()
        .expect("fib payload");
    assert_eq!(fresh_fib.levels.len(), 3);
    assert_eq!(fresh_fib.levels[1].color, Some([0xFF, 0x00, 0x88]));
    assert_eq!(fresh_fib.label_mode, LabelMode::RatioPrice);

    // A tool that was never taught anything still opens factory-fresh.
    let untouched =
        PresetContext::new(&host, ChartSurface::Paper.into()).new_drawing(tool("fib-extension"));
    assert_eq!(untouched.style, tool("fib-extension").default_style());

    // Reset puts the tool back the way it shipped...
    PresetContext::new(&mut host, ChartSurface::Paper.into()).reset_tool_default(fib);
    assert!(!PresetContext::new(&host, ChartSurface::Paper.into()).has_saved_default(fib));
    let after_reset = PresetContext::new(&host, ChartSurface::Paper.into()).new_drawing(fib);
    assert_eq!(
        after_reset
            .payload
            .as_any()
            .downcast_ref::<FibPayload>()
            .expect("fib payload")
            .levels
            .len(),
        factory_levels
    );
    assert_eq!(after_reset.style, fib.default_style());

    // ...and the object on the chart never moved through any of it.
    let on_chart = drawings.items()[0]
        .payload
        .as_any()
        .downcast_ref::<FibPayload>()
        .expect("fib payload");
    assert_eq!(on_chart.levels.len(), 3);
    assert_eq!(drawings.items()[0].style, mine);
}

/// Precedence, stated once: a preset the trader *named* and chose as the
/// default beats one they saved by pressing a button, because naming it
/// was the more deliberate act.
#[test]
fn a_named_default_preset_outranks_the_button_saved_configuration() {
    use super::super::fib::{FibKind, FibPayload};

    let mut host = MemoryPresetHost::default();
    let fib = tool("fib-retracement");
    let mut by_button = FibPayload::new(FibKind::Retracement);
    by_button.levels.truncate(2);
    host.set_default_config(fib.id(), Ground::Light, by_button.export_preset());

    let mut named = FibPayload::new(FibKind::Retracement);
    named.levels.truncate(5);
    host.save_custom_preset(
        fib.id(),
        "mine",
        named.export_preset().expect("export"),
        false,
    );
    host.set_default_preset(fib.id(), Some("mine".to_owned()));

    let fresh = PresetContext::new(&host, ChartSurface::Paper.into()).new_drawing(fib);
    assert_eq!(
        fresh
            .payload
            .as_any()
            .downcast_ref::<FibPayload>()
            .expect("fib payload")
            .levels
            .len(),
        5,
        "the named default preset wins"
    );
}

/// The rectangle a popup must keep clear of is what the tool *paints*,
/// not where its anchors sit. A fixed-range profile carries two anchors at
/// one price and covers the axis; placing against the anchors walks around
/// a thin sliver and lands in the middle of the figure.
#[test]
fn a_tool_that_paints_past_its_anchors_says_so() {
    let chart = PxRect::from_min_max(pos2(0.0, 0.0), pos2(1000.0, 600.0));
    let anchors = PxRect::from_min_max(pos2(300.0, 290.0), pos2(500.0, 310.0));

    let profile = tool("fixed-range-profile");
    let painted = profile.painted_bounds(anchors, chart);
    assert_eq!(
        painted.x_range(),
        anchors.x_range(),
        "its time span is its own"
    );
    assert_eq!(
        (painted.top(), painted.bottom()),
        (chart.top(), chart.bottom()),
        "and it covers every price on screen"
    );

    let vertical = tool("vertical-line");
    assert_eq!(
        (
            vertical.painted_bounds(anchors, chart).top(),
            vertical.painted_bounds(anchors, chart).bottom()
        ),
        (chart.top(), chart.bottom()),
    );

    let horizontal = tool("horizontal-line");
    let painted = horizontal.painted_bounds(anchors, chart);
    assert_eq!(
        (painted.left(), painted.right()),
        (chart.left(), chart.right()),
        "edge to edge"
    );

    // Everything else ends where its anchors do, unchanged.
    let trend = tool("trend-line");
    assert_eq!(trend.painted_bounds(anchors, chart), anchors);
    let rect = tool("rectangle");
    assert_eq!(rect.painted_bounds(anchors, chart), anchors);
}

/// The vector-icon port's contract: every declared polyline has at
/// least two points and stays inside the unit square, so the paint
/// helper never has to clamp. The tools that replaced a lying glyph
/// must actually declare strokes — an accidental `&[]` would silently
/// bring the lozenge back.
#[test]
fn icon_strokes_have_two_points_each_and_stay_in_the_unit_square() {
    for tool in DRAWING_TOOLS {
        for polyline in tool.icon_strokes() {
            assert!(
                polyline.len() >= 2,
                "{}: an icon stroke needs at least two points",
                tool.id()
            );
            for (x, y) in *polyline {
                assert!(
                    (0.0..=1.0).contains(x) && (0.0..=1.0).contains(y),
                    "{}: icon point ({x}, {y}) leaves the unit square",
                    tool.id()
                );
            }
        }
    }
    for id in ["parallel-channel", "fib-retracement", "fib-extension"] {
        assert!(
            !tool(id).icon_strokes().is_empty(),
            "{id} replaced its glyph and must keep vector strokes"
        );
    }
}

/// The letter half of the same port: it lives in the same unit square,
/// is one character rather than a word, and only exists on a tool that
/// draws its own strokes — over a font glyph it would land wherever the
/// typeface happened to leave a gap.
///
/// The two Fib tools are named because the letters are the whole reason
/// the port exists: one leg, one set of rungs, two tools. The letters
/// must differ from each other and share a column and a size, or they
/// stop reading as a choice between two rows and start reading as two
/// unrelated marks.
#[test]
fn icon_letters_stay_in_the_unit_square_and_name_the_two_fib_tools() {
    for tool in DRAWING_TOOLS {
        let Some(letter) = tool.icon_letter() else {
            continue;
        };
        assert!(
            !tool.icon_strokes().is_empty(),
            "{}: a letter needs strokes to sit in",
            tool.id()
        );
        let (x, y) = letter.at;
        assert!(
            (0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y),
            "{}: icon letter at ({x}, {y}) leaves the unit square",
            tool.id()
        );
        assert!(
            letter.height > 0.0 && letter.height <= 1.0,
            "{}: an icon letter is a fraction of the glyph box",
            tool.id()
        );
        assert_eq!(
            letter.text.chars().count(),
            1,
            "{}: the icon has room for a letter, not a word",
            tool.id()
        );
    }
    // A family slot borrows a member's picture, and the same rule holds
    // there: `IconButton` only reaches the letter on the strokes branch,
    // so a family that declared a letter over a font glyph would carry a
    // letter nothing ever paints.
    for family in DRAWING_TOOLS.into_iter().filter_map(DrawingTool::family) {
        if let Some(letter) = family.icon_letter {
            assert!(
                !family.icon_strokes.is_empty(),
                "{}: a family letter needs strokes to sit in",
                family.id
            );
            assert_eq!(
                letter.text.chars().count(),
                1,
                "{}: the slot has room for a letter, not a word",
                family.id
            );
        }
    }
    let retracement = tool("fib-retracement")
        .icon_letter()
        .expect("the retracement icon carries its letter");
    let extension = tool("fib-extension")
        .icon_letter()
        .expect("the extension icon carries its letter");
    assert_ne!(
        retracement.text, extension.text,
        "the two Fib icons must not answer with the same letter"
    );
    assert_eq!(
        (retracement.at.0, retracement.height),
        (extension.at.0, extension.height),
        "the two Fib letters share one column and one size, or they stop reading as a pair"
    );
    assert_ne!(
        retracement.at.1, extension.at.1,
        "each letter takes the corner its own levels leave empty, so the two sit apart"
    );
}

/// The two halves of the note port answer together: `holds_text` is the
/// cheap question the placement path asks with no object in hand, and
/// `inline_text` is the borrow the editor reads. A tool that claimed one
/// and implemented the other would take the caret and then have nowhere
/// to put the words — or hold words nothing ever opens.
#[test]
fn a_tool_that_claims_words_can_actually_hand_them_over() {
    for tool in DRAWING_TOOLS {
        let payload = tool.default_payload();
        assert_eq!(
            tool.holds_text(),
            tool.inline_text(payload.as_ref()).is_some(),
            "{}: holds_text and inline_text disagree",
            tool.id()
        );
        if tool.holds_text() {
            let mut payload = tool.default_payload();
            tool.set_inline_text(payload.as_mut(), "typed".to_owned());
            assert_eq!(
                tool.inline_text(payload.as_ref()),
                Some("typed"),
                "{}: what is written must read back",
                tool.id()
            );
        }
    }
}

/// The dots half of the same port: they live in the same unit square,
/// and a tool only has them alongside strokes — a font glyph draws its
/// own anchors or none at all, and dots floating over one would land
/// wherever the typeface happened to put its ink.
///
/// The two Fib tools are named because their anchor counts are the whole
/// difference between their icons: drop the dots and the flyout offers
/// two rows of the same picture.
#[test]
fn icon_dots_stay_in_the_unit_square_and_only_accompany_strokes() {
    for tool in DRAWING_TOOLS {
        let dots = tool.icon_dots();
        assert!(
            dots.is_empty() || !tool.icon_strokes().is_empty(),
            "{}: anchor dots need strokes to sit on",
            tool.id()
        );
        for (x, y) in dots {
            assert!(
                (0.0..=1.0).contains(x) && (0.0..=1.0).contains(y),
                "{}: icon dot ({x}, {y}) leaves the unit square",
                tool.id()
            );
        }
    }
    for (id, anchors) in [("fib-retracement", 2), ("fib-extension", 2)] {
        assert_eq!(
            tool(id).icon_dots().len(),
            anchors,
            "{id}: the icon marks one dot per anchor of the gesture"
        );
        assert_eq!(
            tool(id).icon_dots().len(),
            tool(id).required_points(),
            "{id}: the icon and the tool must agree on how many anchors it takes"
        );
    }
}

#[test]
fn every_registered_tool_has_metadata_and_a_valid_point_count() {
    let mut ids = Vec::with_capacity(DRAWING_TOOLS.len());
    for tool in DRAWING_TOOLS {
        assert!(!tool.id().is_empty());
        assert!(!ids.contains(&tool.id()), "duplicate tool id {}", tool.id());
        ids.push(tool.id());
        assert!(!tool.icon().is_empty());
        assert!(!tool.settings_title().is_empty());
        assert!(!tool.hover_text().is_empty());
        // Zero anchors is legal for exactly one shape of tool: a
        // freehand one, whose count is whatever the gesture gave. Any
        // other tool answering zero would never complete a draft.
        assert_eq!(
            tool.required_points() == 0,
            tool.freehand(),
            "{} must declare an anchor count unless it is freehand",
            tool.id()
        );
        assert!(
            !tool.freehand() || tool.placement_hint(0).is_some(),
            "{} is placed by a gesture nobody has seen before; it has to say so",
            tool.id()
        );
    }
}

/// A tool of three or more anchors says what every step wants, in words.
///
/// Two anchors need no words: the drag that starts the object also
/// finishes it, so the trader is never left holding one. The third anchor
/// is where they get stranded — the gesture ends, the object sits there,
/// and the `n/N` badge is on the far side of the screen from the cursor.
/// A new tool that stays silent mid-placement fails here rather than in
/// the running app.
#[test]
fn a_tool_that_outlasts_its_drag_says_what_each_step_wants() {
    for tool in DRAWING_TOOLS
        .into_iter()
        .filter(|tool| tool.required_points() >= 3)
    {
        for placed in 1..tool.required_points() {
            assert!(
                tool.placement_hint(placed).is_some(),
                "{} says nothing with {placed} anchors down",
                tool.id()
            );
        }
    }
}

/// The style-default port is additive: a tool that declares nothing is
/// born in the stock look, and the ones that declare are born in their own
/// — the anchored VWAP (a series) in colour, weight and fill together, the
/// ruler with no fill at all.
#[test]
fn style_defaults_are_per_tool_and_additive() {
    let stock = DrawingStyle::default();
    let mut declaring = 0;
    for tool in DRAWING_TOOLS {
        let style = tool.default_style();
        if tool.id() == "anchored-vwap" {
            assert_eq!(style.color, crate::palette::DRAW_CYAN);
            assert!(style.width_px > stock.width_px, "a series outweighs a note");
            assert!(style.fill_alpha > stock.fill_alpha);
            declaring += 1;
        } else if tool.id() == "measure" {
            assert_eq!((style.width_px, style.fill_alpha), (stock.width_px, 0));
            declaring += 1;
        } else {
            assert_eq!(
                (style.width_px, style.fill_alpha),
                (stock.width_px, stock.fill_alpha),
                "{} must keep the stock weight and fill",
                tool.id()
            );
        }
    }
    assert_eq!(declaring, 2, "exactly two tools declare today");
}

/// The context-menu port is additive too: exactly the tools that declare
/// a label appear in the pane's right-click sweep.
#[test]
fn the_context_menu_port_is_declared_not_hardcoded() {
    let labelled: Vec<&str> = DRAWING_TOOLS
        .into_iter()
        .filter_map(|tool| tool.context_menu_label())
        .collect();
    assert_eq!(labelled, vec!["Anchor VWAP here"]);
}

#[test]
fn every_registered_tool_paints_and_hits_its_finished_geometry() {
    let chart = PxRect::from_min_max(pos2(0.0, 0.0), pos2(500.0, 300.0));
    let scale = PriceScale::from_range(0.0, 300.0, 0.0, 300.0);
    for drawing_tool in DRAWING_TOOLS {
        let (points, hit) = drawing_tool.test_geometry();
        if drawing_tool.freehand() {
            // A captured path has no declared length; two points is the
            // shortest thing that is still a stroke.
            assert!(points.len() >= 2, "{} needs a path", drawing_tool.id());
        } else {
            assert_eq!(points.len(), drawing_tool.required_points());
        }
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
            selected: false,
            halo: false,
            content_editing: false,
            text: &crate::UNMEASURED,
        };
        assert!(
            drawing_tool.hit_test(chart, &points, hit, 5.0, &ctxt),
            "{} cannot be selected from its visible geometry",
            drawing_tool.id()
        );

        let mut scene = MarkScene::default();
        drawing_tool.paint(
            &mut scene,
            chart,
            DrawingStyle::default(),
            &points,
            &ctxt,
            false,
        );
        assert!(
            !scene.shapes.is_empty(),
            "{} rendered no geometry",
            drawing_tool.id()
        );
    }
}

/// The extension port, proven end to end: a fake tool with a property no
/// other tool has (`ray_count`) docks through the registry surface alone.
/// Its payload rides the envelope, survives undo snapshots and renders
/// its own inspector tab — with zero edits to the shared model or the
/// central inspector code.
#[test]
fn a_fake_tool_with_its_own_payload_docks_without_touching_the_model() {
    #[derive(Debug, Clone, PartialEq)]
    struct RayPayload {
        ray_count: u32,
    }
    impl DrawingPayload for RayPayload {
        fn clone_box(&self) -> Box<dyn DrawingPayload> {
            Box::new(self.clone())
        }
        fn eq_dyn(&self, other: &dyn DrawingPayload) -> bool {
            other
                .as_any()
                .downcast_ref::<Self>()
                .is_some_and(|other| self == other)
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
            self
        }
    }
    struct RayTool;
    impl MarkTool for RayTool {
        fn id(&self) -> &'static str {
            "test-ray"
        }
        fn name(&self) -> &'static str {
            "Ray fan"
        }
        fn settings_title(&self) -> &'static str {
            "Ray fan settings"
        }
        fn icon(&self) -> &'static str {
            "R"
        }
        fn hover_text(&self) -> &'static str {
            "Ray fan - test tool"
        }
        fn required_points(&self) -> usize {
            1
        }
        fn default_payload(&self) -> Box<dyn DrawingPayload> {
            Box::new(RayPayload { ray_count: 2 })
        }
        fn extra_tab(&self) -> Option<&'static str> {
            Some("Rays")
        }
        fn paint(
            &self,
            painter: &mut MarkScene,
            _chart_rect: PxRect,
            style: DrawingStyle,
            points: &[Px],
            ctxt: &DrawContext<'_>,
        ) {
            let payload = ctxt
                .payload
                .as_any()
                .downcast_ref::<RayPayload>()
                .expect("ray payload");
            if let Some(origin) = points.first() {
                for ray in 0..payload.ray_count {
                    let target = *origin + vec2(40.0, 10.0 * (ray as f32 + 1.0));
                    painter.line_segment([*origin, target], drawing_stroke(style));
                }
            }
        }
        fn hit_test(
            &self,
            _chart_rect: PxRect,
            points: &[Px],
            position: Px,
            radius_px: f32,
            _ctxt: &DrawContext<'_>,
        ) -> bool {
            points
                .first()
                .is_some_and(|point| point.distance(position) <= radius_px * 10.0)
        }
        #[cfg(test)]
        fn test_geometry(&self) -> (Vec<Px>, Px) {
            (vec![pos2(50.0, 50.0)], pos2(60.0, 60.0))
        }
    }
    static RAY: RayTool = RayTool;
    let ray_tool = DrawingTool(&RAY);

    let mut drawings = Drawings::default();
    assert!(drawings.place(ray_tool, ChartPoint::at(1.0, 100.0)));
    // The unique property lives in the payload and rides the undo
    // history exactly like the shared fields do.
    drawings.begin_gesture();
    drawings
        .selected_mut()
        .expect("placement selects")
        .payload
        .as_any_mut()
        .downcast_mut::<RayPayload>()
        .expect("ray payload")
        .ray_count = 5;
    drawings.commit_gesture();
    assert!(drawings.undo(), "the payload edit is one undo entry");
    let restored = drawings.items()[0]
        .payload
        .as_any()
        .downcast_ref::<RayPayload>()
        .expect("ray payload")
        .ray_count;
    assert_eq!(restored, 2, "undo restores the tool-owned property");

    // The tool declares its own inspector tab through the same port every
    // tool uses; the window draws the widgets for it.
    assert_eq!(ray_tool.extra_tab(), Some("Rays"));
}

/// The under-candles pass is a *port*, so it is proved with a second
/// implementation rather than with its one real user.
///
/// Two fakes: one that overrides `paint_under` and one that does not.
/// The second is the whole reason the method has a default body — every
/// registered tool but the volume profile relies on it, and a default
/// that quietly painted something would put every line, note and
/// Fibonacci grid under the price.
#[test]
fn the_background_pass_reaches_a_tool_that_wants_it_and_no_other() {
    use std::cell::Cell;

    thread_local! {
        static UNDER: Cell<usize> = const { Cell::new(0) };
        static OVER: Cell<usize> = const { Cell::new(0) };
    }

    /// Context: draws in both passes, the way the profile does.
    #[derive(Debug)]
    struct Contextual;
    /// Annotation: never overrides `paint_under`, like every other tool.
    #[derive(Debug)]
    struct Annotation;

    macro_rules! stub {
        ($ty:ty, $id:literal) => {
            impl MarkTool for $ty {
                fn id(&self) -> &'static str {
                    $id
                }
                fn name(&self) -> &'static str {
                    $id
                }
                fn settings_title(&self) -> &'static str {
                    $id
                }
                fn icon(&self) -> &'static str {
                    "?"
                }
                fn hover_text(&self) -> &'static str {
                    $id
                }
                fn required_points(&self) -> usize {
                    2
                }
                fn test_geometry(&self) -> (Vec<Px>, Px) {
                    (Vec::new(), Px::ZERO)
                }
                fn paint(
                    &self,
                    _painter: &mut MarkScene,
                    _chart_rect: PxRect,
                    _style: DrawingStyle,
                    _points: &[Px],
                    _ctxt: &DrawContext<'_>,
                ) {
                    OVER.with(|c| c.set(c.get() + 1));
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
            }
        };
    }
    stub!(Contextual, "stub-contextual");
    stub!(Annotation, "stub-annotation");

    // The one override, which is what the profile does for real.
    impl Contextual {
        fn mark_under() {
            UNDER.with(|c| c.set(c.get() + 1));
        }
    }

    let mut painter = MarkScene::default();
    let rect = PxRect::from_min_size(Px::ZERO, vec2(100.0, 100.0));
    let scale = PriceScale::from_range(0.0, 300.0, 0.0, 300.0);
    let payload: Box<dyn DrawingPayload> = Box::new(NoPayload);
    let ctxt = DrawContext {
        appearance: quantick_appearance::ResolvedTheme::bundled_dark(),
        payload: payload.as_ref(),
        anchors: &[],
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

    // The tool that does not override it: the default body runs, paints
    // nothing, and is not silently the over-candles pass either.
    let before_over = OVER.with(Cell::get);
    MarkTool::paint_under(
        &Annotation,
        &mut painter,
        rect,
        DrawingStyle::default(),
        &[],
        &ctxt,
    );
    assert_eq!(
        UNDER.with(Cell::get),
        0,
        "the default background pass draws nothing"
    );
    assert_eq!(
        OVER.with(Cell::get),
        before_over,
        "and it is not quietly the over-candles pass"
    );

    // While the pass it does implement still runs.
    MarkTool::paint(
        &Annotation,
        &mut painter,
        rect,
        DrawingStyle::default(),
        &[],
        &ctxt,
    );
    assert_eq!(OVER.with(Cell::get), before_over + 1);

    // And a tool that wants the pass is reached by it.
    Contextual::mark_under();
    assert_eq!(UNDER.with(Cell::get), 1);
}

/// A drawing's own magnet moves the tools whose anchors follow the pointer,
/// arrow marks included, on its own pane and in every mirror: a tool that
/// snaps by its own rule (the anchored VWAP) carries none, whatever its flag
/// says.
#[test]
fn only_a_pointer_anchored_tool_honours_its_own_magnet() {
    let mut drawings = Drawings::default();
    drawings.place(tool("horizontal-line"), ChartPoint::at(2.0, 100.0));
    drawings.place(tool("arrow-mark-up"), ChartPoint::at(3.0, 100.0));
    drawings.place(tool("anchored-vwap"), ChartPoint::at(4.0, 100.0));
    for index in 0..3 {
        assert!(drawings.set_magnet_at(index, true));
    }
    let [line, mark, vwap] = drawings.items() else {
        panic!("three objects placed");
    };
    assert!(line.takes_magnet() && line.own_magnet());
    assert!(mark.takes_magnet() && mark.own_magnet());
    assert!(vwap.magnet && !vwap.takes_magnet() && !vwap.own_magnet());
}

/// The call's switch: an unknown id and an anchored VWAP asked on are
/// refused, off is accepted on any tool, and `changed` says whether the flag
/// moved.
#[test]
fn set_own_magnet_refuses_what_the_bar_would_not_offer() {
    let mut drawings = Drawings::default();
    drawings.place(tool("horizontal-line"), ChartPoint::at(2.0, 100.0));
    drawings.place(tool("anchored-vwap"), ChartPoint::at(3.0, 100.0));
    let [line, mark] = [0, 1].map(|index| drawings.items()[index].id);
    assert_eq!(drawings.set_own_magnet(DrawingId(999), true), Err(None));
    assert_eq!(drawings.set_own_magnet(line, true), Ok(true));
    assert_eq!(drawings.set_own_magnet(line, true), Ok(false));
    let refused = drawings.set_own_magnet(mark, true);
    assert!(matches!(refused, Err(Some((_, "anchored-vwap")))));
    assert_eq!(drawings.set_own_magnet(mark, false), Ok(false));
}

/// Save as default on a position stores its colours, opacity and ratio
/// together, per tool — a custom ratio as the prices make it — and reset
/// gives the factory look back.
#[test]
fn a_positions_saved_default_carries_its_look_and_its_custom_ratio_per_tool() {
    let mut host = MemoryPresetHost::default();
    let paper = ChartSurface::Paper.into();
    let long = tool("long-position");
    let short = tool("short-position");
    let mut placed = PresetContext::new(&host, paper).new_drawing(long);
    let mine = PositionPayload {
        ratio: 1.3,
        projected_offset: Some(13.0),
        target_rgb: [0x11, 0x22, 0x33],
        stop_rgb: [0x44, 0x55, 0x66],
        zone_opacity_pct: 35,
    };
    placed.payload = Box::new(mine.clone());
    let mut drawings = Drawings::default();
    update(
        &mut drawings,
        DrawingIntent::Place(Placement {
            tool: long,
            points: vec![ChartPoint::at(1.0, 100.0), ChartPoint::at(9.0, 90.0)],
            band: DrawingBand::Price,
            opening: placed,
            author: None,
            name: None,
            text: None,
        }),
    );
    PresetContext::new(&mut host, paper).save_tool_default(&drawings.items()[0].clone());
    let opened = PresetContext::new(&host, paper).new_drawing(long);
    let opened = opened
        .payload
        .as_any()
        .downcast_ref::<PositionPayload>()
        .unwrap();
    assert_eq!(
        *opened,
        PositionPayload {
            projected_offset: None,
            ..mine
        },
        "the look and the ratio, never one chart's pin or width"
    );
    let other = PresetContext::new(&host, paper).new_drawing(short);
    let other = other
        .payload
        .as_any()
        .downcast_ref::<PositionPayload>()
        .unwrap();
    assert_eq!(*other, PositionPayload::default(), "short keeps its own");
    PresetContext::new(&mut host, paper).reset_tool_default(long);
    let reset = PresetContext::new(&host, paper).new_drawing(long);
    let reset = reset
        .payload
        .as_any()
        .downcast_ref::<PositionPayload>()
        .unwrap();
    assert_eq!(*reset, PositionPayload::default());
}

/// Save as default stores the ratio the plan's prices make, which is what
/// the bar shows, even for a plan saved before the stored ratio followed a
/// pinned leg.
#[test]
fn a_saved_position_default_stores_the_ratio_its_prices_make() {
    let mut host = MemoryPresetHost::default();
    let paper = ChartSurface::Paper.into();
    let long = tool("long-position");
    let mut drawings = Drawings::default();
    let mut opening = PresetContext::new(&host, paper).new_drawing(long);
    // Entry 100, stop 90, target pinned at 115: 1 : 1.5, while the stored
    // ratio still says 2.
    opening.payload = Box::new(PositionPayload {
        ratio: 2.0,
        projected_offset: Some(15.0),
        ..PositionPayload::default()
    });
    update(
        &mut drawings,
        DrawingIntent::Place(Placement {
            tool: long,
            points: vec![ChartPoint::at(1.0, 100.0), ChartPoint::at(9.0, 90.0)],
            band: DrawingBand::Price,
            opening,
            author: None,
            name: None,
            text: None,
        }),
    );
    let drawing = drawings.items()[0].clone();
    crate::position_edit::apply_position_default(
        &mut PresetContext::new(&mut host, paper),
        &drawing,
        crate::position_edit::PositionDefault::Save,
    )
    .unwrap();
    let opened =
        crate::position_edit::opening_position(&PresetContext::new(&host, paper), long).unwrap();
    assert!((opened.ratio - 1.5).abs() < 1e-9, "{}", opened.ratio);
}
