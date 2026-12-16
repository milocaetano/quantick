use super::*;

/// A frame nobody builds is a surface nobody draws. The strip and the
/// lane's marks are the two surfaces that need the projection without
/// being the depth map or the bubbles, so each of them alone has to keep
/// it running — otherwise the lane sits reserved and unmarked (a band you
/// cannot tell from a dead feed) while its menu entry reads as on.
/// The two panes are configured apart, so the right-click has to say which
/// one it landed on — and it says so from the divider the draw published,
/// not from a second copy of the lane's geometry.
#[test]
fn a_right_click_is_the_tapes_only_on_the_tapes_side_of_the_divider() {
    let mut pane = ChartPane::flow(1, BarSpec::Tick(50), "TESTUSDT".to_owned());

    // No lane drawn yet: there is one pane, and every click is its.
    assert!(!pane.frame.click_on_tape(0.0));
    assert!(!pane.frame.click_on_tape(999.0));

    pane.frame.lane_divider_x = Some(700.0);
    assert!(!pane.frame.click_on_tape(699.9), "the candles' last pixel");
    assert!(
        pane.frame.click_on_tape(700.0),
        "the divider belongs to the tape"
    );
    assert!(
        pane.frame.click_on_tape(880.0),
        "and so does everything past it"
    );

    // A lane that goes away takes its side of the question with it: no
    // click may configure a tape that is no longer drawn.
    pane.frame.lane_divider_x = None;
    assert!(!pane.frame.click_on_tape(880.0));
}

/// A chart that has never been configured follows the window's setup —
/// which is what keeps one chart behaving like a global preference —
/// and a chart configured on its own ignores it, which is what a split
/// layout needs. Inverting this resolution would silently give both
/// charts one reading.
#[test]
fn a_chart_follows_the_window_until_it_is_configured_itself() {
    use quantick_stores::footprint_config::{FootprintConfig, FootprintStyle};
    let mut pane = ChartPane::flow(1, BarSpec::Tick(50), "TESTUSDT".to_owned());
    let window = FootprintConfig::default();
    assert_eq!(pane.footprint_config(&window), &window, "virgin follows");

    let own = FootprintConfig {
        style: FootprintStyle::Ladder,
        show_numbers: false,
        ..FootprintConfig::default()
    };
    pane.set_footprint_override(Some(own.clone()));
    assert_eq!(
        pane.footprint_config(&window),
        &own,
        "configured keeps its own"
    );
    assert_ne!(pane.footprint_config(&window), &window);

    // "follow the default again".
    pane.set_footprint_override(None);
    assert_eq!(pane.footprint_config(&window), &window);
}

/// A fixed-range profile is the footprint ladders' second consumer: with
/// the layer itself hidden, a placed (or in-flight) profile object keeps
/// accumulation wanted, and deleting the last one releases it — the gate
/// `draw_chart` feeds into `set_footprint_enabled`.
#[test]
fn a_range_profile_drawing_wants_the_footprint_ladders() {
    let mut pane = ChartPane::flow(1, BarSpec::Tick(50), "TESTUSDT".to_owned());
    assert!(!pane.wants_range_profile(), "empty store wants nothing");

    let frvp = quantick_drawings::DRAWING_TOOLS
        .into_iter()
        .find(|tool| tool.id() == quantick_drawings::frvp::TOOL_ID)
        .expect("frvp is registered");
    // The first anchor alone is an in-flight draft — accumulation must
    // already be on, or the preview would show an empty profile.
    assert!(
        !pane
            .drawings
            .place(frvp, quantick_drawings::ChartPoint::at(1.0, 100.0))
    );
    assert!(pane.wants_range_profile(), "a draft already wants ladders");
    assert!(
        pane.drawings
            .place(frvp, quantick_drawings::ChartPoint::at(5.0, 105.0))
    );
    assert!(pane.wants_range_profile());

    assert_eq!(
        pane.drawings.delete_selected(false),
        quantick_drawings::DeleteOutcome::Deleted
    );
    assert!(
        !pane.wants_range_profile(),
        "deleting the last profile releases the ladders"
    );
}

/// …and wanting the ladders is *not* asking for the layer. The two were
/// one flag once, and the trader saw the result: a profile dropped on a
/// fresh chart restyled every candle — sidebar lane, faded body, spacing
/// that opened up as they zoomed — for a footprint that never painted.
/// The candle dressing reads `layer_visible`, the accumulation switch
/// reads this; they must be able to disagree.
#[test]
fn a_range_profile_wants_the_ladders_without_asking_for_the_layer() {
    let style = crate::style::ChartStyle::default();
    let mut pane = ChartPane::flow(1, BarSpec::Tick(50), "TESTUSDT".to_owned());
    let frvp = quantick_drawings::DRAWING_TOOLS
        .into_iter()
        .find(|tool| tool.id() == quantick_drawings::frvp::TOOL_ID)
        .expect("frvp is registered");
    assert!(
        !pane
            .drawings
            .place(frvp, quantick_drawings::ChartPoint::at(1.0, 100.0))
    );
    assert!(
        pane.drawings
            .place(frvp, quantick_drawings::ChartPoint::at(5.0, 105.0))
    );

    assert!(
        pane.wants_range_profile(),
        "the profile folds ladders, so accumulation is on"
    );
    assert!(
        !pane.layer_visible(ChartLayer::Footprint, &style),
        "and the layer is still hidden, so the candles are not dressed"
    );

    pane.set_layer_visible(
        ChartLayer::Footprint,
        true,
        &mut quantick_layers::LayerActions::default(),
    );
    assert!(
        pane.layer_visible(ChartLayer::Footprint, &style),
        "turning the layer on is the only thing that dresses a candle"
    );
    assert!(pane.wants_range_profile());
}

/// The tape switch reaches the canvas through one number: the band's
/// width. Zero is what every downstream reader already treats as "there is
/// no lane" — no divider, so no carve, no rungs, no tape time axis.
#[test]
fn a_tape_that_is_off_publishes_no_divider_for_anything_to_hang_off() {
    use quantick_orderflow::LiveLaneStyle;
    let chart = egui::Rect::from_min_max(egui::pos2(60.0, 80.0), egui::pos2(1_000.0, 700.0));

    let mut lane = LiveLaneStyle::default();
    let on = lane.resolved_width_px(chart.width());
    assert!(on > 0.0, "a tape that is on reserves a band");
    assert!(
        quantick_chart::flow_geometry::lane_divider_x(crate::scene_painter::flow_rect(chart), on)
            .is_some()
    );
    assert!(lane_rungs(on) > 0, "and a ladder is walked for it");

    lane.enabled = false;
    let off = lane.resolved_width_px(chart.width());
    assert_eq!(off, 0.0, "a tape that is off reserves nothing");
    assert!(
        quantick_chart::flow_geometry::lane_divider_x(crate::scene_painter::flow_rect(chart), off)
            .is_none(),
        "so the canvas is not split and the candles take all of it"
    );
    assert_eq!(lane_rungs(off), 0, "and no ladder is walked on its account");
}

/// The tape's lane is a live region, not a canvas. A drawing that ran
/// across it painted over the flow — and worse, the painted end and the
/// grabbable end were different pixels, because paint used the whole
/// chart while placement stopped at the divider.
#[test]
fn the_drawing_band_stops_at_the_live_lane() {
    let chart = egui::Rect::from_min_max(egui::pos2(60.0, 80.0), egui::pos2(1_000.0, 700.0));
    let mut pane = ChartPane::flow(1, BarSpec::Tick(50), "TESTUSDT".to_owned());

    pane.frame.lane_divider_x = None;
    assert_eq!(
        crate::bands::drawing_area(chart, pane.frame.lane_divider_x),
        chart,
        "no lane, no carve — the whole chart is the canvas"
    );

    pane.frame.lane_divider_x = Some(880.0);
    let band = crate::bands::drawing_area(chart, pane.frame.lane_divider_x);
    assert_eq!(band.right(), 880.0, "the band ends where the lane begins");
    assert_eq!(band.left(), chart.left());
    assert_eq!(band.y_range(), chart.y_range());

    // A divider reported outside the chart cannot make the band bigger
    // than the chart or invert it.
    pane.frame.lane_divider_x = Some(5_000.0);
    assert_eq!(
        crate::bands::drawing_area(chart, pane.frame.lane_divider_x).right(),
        chart.right()
    );
    pane.frame.lane_divider_x = Some(-40.0);
    let degenerate = crate::bands::drawing_area(chart, pane.frame.lane_divider_x);
    assert!(degenerate.right() >= degenerate.left());
}

/// A pane carrying one indicator pane of `kind`, with `columns` of
/// committed values — the fixture every band test starts from.
#[test]
fn ingesting_prints_hands_the_tape_grid_to_the_order_flow_engine() {
    // The whole fix hangs off this wiring: the detector can be right and
    // the engine willing, and the ladder still draws the wrong rows if
    // nothing carries the answer between them. Nothing else in the suite
    // would notice that call going missing.
    let mut pane = ChartPane::flow(1, BarSpec::Tick(1000), "WINV26".to_owned());
    assert!(
        pane.orderflow.is_some(),
        "a flow pane is the one that owns the engine under test",
    );
    let before = pane
        .orderflow
        .as_mut()
        .map(OrderflowView::base_capture_grouping_for_test)
        .expect("flow pane has an engine");

    // B3's mini index: every print a multiple of five, and no depth event
    // anywhere — exactly what a market replay delivers.
    for (i, price) in [
        "174565", "174570", "174560", "174570", "174585", "174580", "174570", "174575", "174590",
        "174585",
    ]
    .iter()
    .enumerate()
    {
        pane.ingest_live_trade(&quantick_engine::Trade {
            agg_id: i as u64,
            timestamp_ms: 1_000 + i as i64 * 100,
            price: price.parse::<Decimal>().unwrap(),
            quantity: Decimal::ONE,
            side: quantick_engine::Side::Buy,
        });
    }

    assert_eq!(pane.series.state.tape_price_step(), Some(Decimal::from(5)));
    let after = pane
        .orderflow
        .as_mut()
        .map(OrderflowView::base_capture_grouping_for_test)
        .expect("flow pane has an engine");
    assert_ne!(after, before, "the engine never heard the tape's grid");
    assert_eq!(after, Decimal::from(5));
}

#[test]
fn backfilled_history_hands_the_tape_grid_over_too() {
    // History arrives as one batch before the first live print, so a chart
    // wired only on the live path draws its whole first screen on the
    // wrong rows and then quietly corrects itself.
    let mut pane = ChartPane::flow(1, BarSpec::Tick(1000), "WDOU26".to_owned());
    let history: Vec<quantick_engine::Trade> = [
        "5216.0", "5216.5", "5217.0", "5216.5", "5215.5", "5217.5", "5218.0", "5217.0", "5216.0",
        "5215.5",
    ]
    .iter()
    .enumerate()
    .map(|(i, price)| quantick_engine::Trade {
        agg_id: i as u64,
        timestamp_ms: 1_000 + i as i64 * 100,
        price: price.parse::<Decimal>().unwrap(),
        quantity: Decimal::ONE,
        side: quantick_engine::Side::Buy,
    })
    .collect();
    pane.ingest_backfill(&history);

    assert_eq!(
        pane.orderflow
            .as_mut()
            .map(OrderflowView::base_capture_grouping_for_test),
        Some("0.5".parse::<Decimal>().unwrap()),
    );
}

/// The lane divider is last frame's: after a layout change it can sit left of
/// the price band's new edge. A right-drag clamps its pointer between the two,
/// and an inverted clamp is a panic, not an empty range.
#[test]
fn a_right_drag_survives_a_stale_divider_left_of_the_band() {
    let ctx = egui::Context::default();
    let mut pane = pane_with_timed_bars(200);
    let _ = drive_navigation(&mut pane, &ctx, TEST_PLOT, Vec::new());
    let areas = test_areas(&pane, TEST_PLOT);
    pane.frame.lane_divider_x = Some(areas.chart.left() - 40.0);
    let pos = areas.chart.center();
    let events = vec![
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Secondary,
            pressed: true,
            modifiers: egui::Modifiers::default(),
        },
    ];
    let _ = drive_navigation(&mut pane, &ctx, TEST_PLOT, events);
}

/// The pane's header is its handle into its own settings, so — like the
/// chevron and the divider before it — arming a drawing tool must not
/// silently take it away, and it must not overlap the chevron, which means
/// something else.
#[test]
fn the_pane_header_is_chrome_and_never_overlaps_the_chevron() {
    let pane = pane_with_indicator("native.cvd", vec![vec![0.0, 40.0]]);
    let areas = test_areas(&pane, TEST_PLOT);
    let slot = areas.indicator_panes.first().expect("one pane");
    let header = pane_header_rect(slot.rect, slot.collapsed, slot.header_height);
    let chevron = pane_disclosure_rect(slot.rect, slot.collapsed);

    assert!(header.is_positive(), "an open pane has a header row");
    assert!(
        !header.intersects(chevron) || header.left() >= chevron.right(),
        "one rect, one meaning: {header:?} vs {chevron:?}"
    );
    assert!(
        slot.rect.contains(header.center()),
        "the header is inside its own pane"
    );
    assert!(super::primary_button::pane_chrome_hit(
        &areas,
        header.center()
    ));

    // A collapsed strip has no header of its own: the strip *is* the
    // disclosure, and reads its double click from there.
    assert!(!pane_header_rect(slot.rect, true, slot.header_height).is_positive());
}

/// egui gives an overlapping rect to whoever registers last, and both the
/// chevron and the divider register after the canvas. The drawing path
/// reads the raw pointer instead of a response, so it has to honour that
/// order itself — or arming a tool silently kills both controls.
#[test]
fn the_chevron_and_the_divider_are_never_drawing_surfaces() {
    let pane = pane_with_indicator("native.cvd", vec![vec![0.0, 1.0]]);
    let areas = test_areas(&pane, TEST_PLOT);
    let slot = areas.indicator_panes.first().expect("one indicator pane");
    let chevron = pane_disclosure_rect(slot.rect, slot.collapsed);
    assert!(super::primary_button::pane_chrome_hit(
        &areas,
        chevron.center()
    ));
    assert!(super::primary_button::pane_chrome_hit(
        &areas,
        egui::pos2(slot.rect.center().x, slot.rect.top())
    ));
    assert!(
        !super::primary_button::pane_chrome_hit(&areas, slot.rect.center()),
        "the middle of the pane is canvas"
    );
}

/// The x axis belongs to every chart. Dragging the time strip squeezes or
/// stretches the candles of the pane whose strip is under the pointer —
/// the flow pane *and* the timeframe pane beside it, which is the whole
/// point of the gesture living on each pane's own axis.
#[test]
fn dragging_the_time_strip_zooms_the_pane_it_belongs_to() {
    let ctx = egui::Context::default();
    for (label, mut pane) in [
        (
            "flow",
            ChartPane::flow(1, BarSpec::Tick(50), "TESTUSDT".to_owned()),
        ),
        ("time", ChartPane::time(2, 60_000)),
    ] {
        let start = test_areas(&pane, TEST_PLOT).time_strip.center();

        let before = pane.model.viewport.px_per_bar();
        drag_across(&mut pane, &ctx, TEST_PLOT, start, -120.0);
        let squeezed = pane.model.viewport.px_per_bar();
        assert!(
            squeezed < before,
            "{label}: dragging left squeezes ({squeezed} vs {before})"
        );

        drag_across(&mut pane, &ctx, TEST_PLOT, start, 120.0);
        assert!(
            pane.model.viewport.px_per_bar() > squeezed,
            "{label}: dragging right stretches again"
        );
    }
}
