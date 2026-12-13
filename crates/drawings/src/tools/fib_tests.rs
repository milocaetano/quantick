use super::*;

const EPS: f64 = 1e-9;

fn close(left: f64, right: f64) -> bool {
    (left - right).abs() < EPS
}

/// Each letter takes the corner its *own* drawing leaves empty, which is
/// why the retracement's sits high and the projection's low: the rungs
/// are what moved between the two icons, and the letter follows the free
/// space rather than a fixed corner.
#[test]
fn the_two_fib_letters_take_opposite_corners() {
    assert!(
        FIB_RETRACEMENT_LETTER.at.1 < 0.5,
        "the R sits high, above the rungs hanging inside the move"
    );
    assert!(
        FIB_EXTENSION_LETTER.at.1 > 0.5,
        "the P sits low, under the rungs projected past the move"
    );
}

/// A retracement runs *backwards* along the move: 0 % at the end of it,
/// 100 % at where it started. So on a fall drawn top-down, 61.8 % is high
/// on the chart — that is what "price gave back 61.8 % of the drop"
/// means, and where the trader waits for the bounce to stall. It used to
/// be mirrored, putting 61.8 % near the low and naming every level wrong.
#[test]
fn retracement_measures_how_much_of_the_move_was_given_back() {
    // Down move: A above B (the prototype's 71,824.50 -> 69,111.50).
    let (a, b) = (71_824.50, 69_111.50);
    let span = a - b;
    let golden = [
        (0.0, b),
        (0.236, b + span * 0.236),
        (0.382, b + span * 0.382),
        (0.5, b + span * 0.5),
        (0.618, b + span * 0.618),
        (0.786, b + span * 0.786),
        (1.0, a),
    ];
    for (ratio, expected) in golden {
        let price = level_price(FibKind::Retracement, false, a, b, b, ratio).unwrap();
        assert!(
            close(price, expected),
            "ratio {ratio}: {price} vs {expected}"
        );
    }
    assert!(
        level_price(FibKind::Retracement, false, a, b, b, 0.618).unwrap() > (a + b) / 2.0,
        "on a fall, the 61.8 % line sits in the upper half of the move"
    );

    // Up move mirrors exactly: 61.8 % given back of a 100 -> 200 rally is
    // 200 - 0.618 * 100.
    let price = level_price(FibKind::Retracement, false, 100.0, 200.0, 200.0, 0.618).unwrap();
    assert!(close(price, 138.2), "{price}");
    assert!(
        level_price(FibKind::Retracement, false, 100.0, 200.0, 200.0, 0.618).unwrap() < 150.0,
        "on a rally, the 61.8 % line sits in the lower half of the move"
    );
}

/// The log formulas must land on the same two ends as the linear ones,
/// or a trader switching the scale sees the levels renamed.
#[test]
fn the_log_retracement_shares_the_linear_ones_endpoints() {
    let (a, b) = (71_824.50, 69_111.50);
    let zero = level_price(FibKind::Retracement, true, a, b, b, 0.0).unwrap();
    let one = level_price(FibKind::Retracement, true, a, b, b, 1.0).unwrap();
    assert!(close(zero, b), "0 % is the end of the move: {zero}");
    assert!(close(one, a), "100 % is where it started: {one}");
    let middle = level_price(FibKind::Retracement, true, a, b, b, 0.618).unwrap();
    assert!(
        middle > (a + b) / 2.0,
        "and 61.8 % is still high on a fall: {middle}"
    );
}

#[test]
fn extension_projects_the_impulse_from_origin_c_and_reverse_keeps_c() {
    let (a, b, c) = (100.0, 150.0, 120.0);
    let price = level_price(FibKind::Extension, false, a, b, c, 1.618).unwrap();
    assert!(close(price, 120.0 + 50.0 * 1.618));
    // Reverse swaps A and B and never moves C.
    let reversed = level_price(FibKind::Extension, false, b, a, c, 1.618).unwrap();
    assert!(close(reversed, 120.0 - 50.0 * 1.618));
}

#[test]
fn log_formulas_compound_the_ratio_of_prices() {
    // Retracement: P(r) = PA * (PB/PA)^r.
    let price = level_price(FibKind::Retracement, true, 100.0, 400.0, 400.0, 0.5).unwrap();
    assert!(close(price, 200.0), "half the log move of 100->400 is 200");
    // Extension: P(r) = PC * (PB/PA)^r.
    let projected = level_price(FibKind::Extension, true, 100.0, 400.0, 50.0, 0.5).unwrap();
    assert!(close(projected, 100.0));
    // Reverse swaps A/B: the ratio of prices inverts.
    let reversed = level_price(FibKind::Retracement, true, 400.0, 100.0, 100.0, 0.5).unwrap();
    assert!(close(reversed, 200.0));
}

#[test]
fn log_refuses_non_positive_prices_instead_of_guessing() {
    assert!(level_price(FibKind::Retracement, true, 0.0, 10.0, 10.0, 0.5).is_none());
    assert!(level_price(FibKind::Extension, true, 10.0, 20.0, -5.0, 0.5).is_none());
    assert!(!log_scale_allowed(-1.0, 2.0, 3.0));
    // Linear never needs the guard.
    assert!(level_price(FibKind::Retracement, false, -10.0, 10.0, 10.0, 0.5).is_some());
}

#[test]
fn the_ratio_parser_reads_ratios_percents_and_decimal_commas() {
    assert!(close(parse_ratio(".618").unwrap(), 0.618));
    assert!(close(parse_ratio("0.618").unwrap(), 0.618));
    assert!(close(parse_ratio("61.8%").unwrap(), 0.618));
    assert!(close(parse_ratio("0,618").unwrap(), 0.618));
    assert!(close(parse_ratio("61,8 %").unwrap(), 0.618));
    assert!(close(parse_ratio("-0.272").unwrap(), -0.272));
    assert!(close(parse_ratio("161.8%").unwrap(), 1.618));
    assert!(parse_ratio("abc").is_none());
    assert!(parse_ratio("").is_none());
    assert!(parse_ratio("inf").is_none());
}

#[test]
fn presets_start_every_fib_and_round_trip_through_the_preset_format() {
    let mut payload = FibPayload::new(FibKind::Retracement);
    assert_eq!(payload.levels.len(), 7, "Standard retracement has 7 levels");
    payload.levels[1].label = "golden".to_owned();
    payload.levels[1].color = Some([255, 159, 67]);
    payload.levels[1].fill_to_next = true;
    payload.band_alpha = 40;
    payload.label_mode = LabelMode::RatioPrice;
    payload.extend = Extend::Right;

    let exported = payload.export_preset().expect("fib exports its preset");
    let mut restored = FibPayload::new(FibKind::Retracement);
    assert!(restored.import_preset(&exported));
    assert_eq!(restored, payload, "the preset format round-trips");

    // A preset of the other kind is refused, not misapplied.
    let mut extension = FibPayload::new(FibKind::Extension);
    assert!(!extension.import_preset(&exported));
}

#[test]
fn imports_reject_broken_or_future_preset_files() {
    let mut payload = FibPayload::new(FibKind::Retracement);
    let mut exported = payload.export_preset().unwrap();
    let table = exported.as_table_mut().unwrap();
    table.insert("version".into(), toml::Value::Integer(99));
    assert!(
        !payload.import_preset(&exported),
        "an unknown version must not half-apply"
    );
}

#[test]
fn duplicate_ratios_within_tolerance_are_rejected() {
    let payload = FibPayload::new(FibKind::Retracement);
    assert!(payload.is_duplicate(0.618, None));
    assert!(payload.is_duplicate(0.618 + RATIO_DUPLICATE_TOLERANCE / 2.0, None));
    assert!(
        !payload.is_duplicate(0.618, Some(4)),
        "a level may keep its own ratio"
    );
    assert!(!payload.is_duplicate(0.9, None));
}

#[test]
fn labels_follow_the_mode_and_custom_text() {
    let level = FibLevelSpec::new(0.618);
    assert_eq!(
        format_label(LabelMode::PercentPrice, &level, 70_147.866),
        "61.8% \u{00b7} 70147.87"
    );
    assert_eq!(
        format_label(LabelMode::RatioPrice, &level, 70_147.866),
        "0.618 \u{00b7} 70147.87"
    );
    assert_eq!(
        format_label(LabelMode::PriceOnly, &level, 70_147.866),
        "70147.87"
    );
    let mut named = FibLevelSpec::new(0.618);
    named.label = "golden".to_owned();
    assert_eq!(
        format_label(LabelMode::PercentPrice, &named, 1.0),
        "golden \u{00b7} 1"
    );
}

#[test]
fn the_label_cache_rebuilds_only_when_prices_or_config_change() {
    let mut payload = FibPayload::new(FibKind::Retracement);
    let first = labels_for(&payload, 200.0, 100.0, 100.0, false)
        .labels
        .clone();
    assert_eq!(first.len(), 7);
    let again = labels_for(&payload, 200.0, 100.0, 100.0, false)
        .labels
        .clone();
    assert_eq!(first, again);
    // A config edit bumps the revision and the labels follow.
    payload.levels[0].label = "top".to_owned();
    payload.touch();
    let after = labels_for(&payload, 200.0, 100.0, 100.0, false);
    assert!(after.labels[0].starts_with("top"));
}

/// The drag is the whole reading gesture: press on the swing low, pull up
/// and to the right, watch the levels fill in the leg under the pointer.
/// The draft preview completes the geometry with the hovered point, so
/// this is exactly the span a half-placed retracement paints — from the
/// anchor that is already down to where the pointer is now, and no
/// further. Both halves were reported from the running build.
#[test]
fn a_retracement_being_dragged_spans_the_first_click_to_the_pointer() {
    let chart = PxRect::from_min_max(pos2(0.0, 0.0), pos2(1000.0, 500.0));
    // Anchor down at x = 200, pointer at x = 620: what the preview holds
    // mid-drag, up and to the right.
    let dragging = [pos2(200.0, 420.0), pos2(620.0, 90.0)];
    let (left, right) = level_span(
        &dragging,
        chart,
        Extend::for_kind(FibKind::Retracement),
        0.0,
    );
    assert!(
        (left - 200.0).abs() < f32::EPSILON,
        "the levels must begin at the first click, not at the pointer: {left}"
    );
    assert!(
        (right - 620.0).abs() < f32::EPSILON,
        "and end under the pointer rather than running to the edge: {right}"
    );
}

/// A fresh extension is finite and starts at its newest anchor: its
/// levels run its reach past the leg, and running them on to the chart's
/// edge is an opt-in on the Levels tab.
#[test]
fn a_fresh_extension_starts_at_its_newest_anchor() {
    let chart = PxRect::from_min_max(pos2(0.0, 0.0), pos2(1000.0, 500.0));
    let placed = [pos2(200.0, 420.0), pos2(400.0, 90.0), pos2(620.0, 260.0)];
    let (left, right) = level_span(&placed, chart, Extend::for_kind(FibKind::Extension), 150.0);
    assert!(
        (left - 620.0).abs() < f32::EPSILON,
        "starts at the newest anchor: {left}"
    );
    assert!(
        (right - 770.0).abs() < f32::EPSILON,
        "ends one reach later, not at the chart's edge: {right}"
    );
    let (from, to) = level_span(&placed, chart, Extend::Forward, 150.0);
    assert!((from - 620.0).abs() < f32::EPSILON && (to - 1000.0).abs() < f32::EPSILON);
}

fn context<'a>(
    payload: &'a FibPayload,
    anchors: &'a [crate::ChartPoint],
    scale: &'a crate::chart::PriceScale,
    selected: bool,
    halo: bool,
) -> DrawContext<'a> {
    DrawContext {
        appearance: quantick_appearance::ResolvedTheme::bundled_dark(),
        payload,
        anchors,
        scale,
        px_per_bar: 1.0,
        unit: super::super::ValueUnit::Price,
        primary_band: true,
        style: DrawingStyle::default(),
        selected,
        halo,
        content_editing: false,
        text: &crate::UNMEASURED,
    }
}

fn anchors(prices: &[f64]) -> Vec<crate::ChartPoint> {
    prices
        .iter()
        .enumerate()
        .map(|(index, &price)| crate::ChartPoint::at(index as f32, price))
        .collect()
}

/// Both Fib tools open finite: a retracement between its anchors, an
/// extension past its last one; running on to the chart's edge is an
/// opt-in on the Levels tab.
#[test]
fn each_fib_kind_opens_with_the_span_its_own_question_asks_for() {
    for (id, expected) in [
        ("fib-retracement", Extend::Anchors),
        ("fib-extension", Extend::Projection),
    ] {
        let payload = crate::DrawingTool::by_id(id).unwrap().default_payload();
        let fib = payload.as_any().downcast_ref::<FibPayload>().unwrap();
        assert_eq!(fib.extend, expected, "{id}");
    }
}

/// The drag is the whole gesture now: A→B places the extension, and its
/// levels hang from B by the size of that move — linear and log.
#[test]
fn a_new_extension_projects_the_leg_forward_from_b() {
    assert_eq!(FibKind::Extension.required_points(), 2);
    assert!(FibKind::Extension.accepts_points(2));
    assert!(FibKind::Extension.accepts_points(LEGACY_EXTENSION_POINTS));
    assert!(!FibKind::Retracement.accepts_points(3));

    let scale = crate::chart::PriceScale::from_range(0.0, 1000.0, 0.0, 1000.0);
    let mut payload = FibPayload::new(FibKind::Extension);
    let placed = anchors(&[100.0, 150.0]);
    let ctxt = context(&payload, &placed, &scale, false, false);
    let Anchors { a, b, c } = anchor_prices(&payload, &ctxt).expect("two anchors complete it");
    for ratio in [0.618, 1.0, 1.618] {
        let linear = level_price(FibKind::Extension, false, a, b, c, ratio).unwrap();
        assert!(close(linear, 150.0 + 50.0 * ratio), "{ratio}: {linear}");
        let log = level_price(FibKind::Extension, true, a, b, c, ratio).unwrap();
        assert!(close(log, 150.0 * 1.5_f64.powf(ratio)), "{ratio}: {log}");
    }

    // The log flag reads the same origin through the paint path.
    payload.log_scale = true;
    let ctxt = context(&payload, &placed, &scale, false, false);
    let Anchors { a, b, c } = anchor_prices(&payload, &ctxt).unwrap();
    assert!(effective_log(&payload, a, b, c));
}

/// A projection saved with three anchors loads as it was: the payload a
/// workspace or the control plane wrote before the two-anchor gesture,
/// with its own origin C, paints its levels at exactly the prices the
/// three-anchor formula gave — never silently moved to B.
#[test]
fn a_legacy_three_anchor_extension_keeps_its_origin_and_its_prices() {
    const LEGACY_PAYLOAD: &str = r#"
            version = 1
            kind = "Extension"
            band_alpha = 24
            label_mode = "PercentPrice"
            label_position = "RightOutside"
            extend = "Forward"

            [[levels]]
            ratio = 1.0
            label = ""
            visible = true
            fill_to_next = false

            [[levels]]
            ratio = 1.618
            label = ""
            visible = true
            fill_to_next = false

            [[levels]]
            ratio = 2.618
            label = ""
            visible = true
            fill_to_next = false
        "#;
    let value: toml::Value = toml::from_str(LEGACY_PAYLOAD).expect("legacy payload parses");
    let mut payload = FibPayload::new(FibKind::Extension);
    assert!(payload.import_preset(&value), "the legacy payload loads");

    // Impulse 100 -> 150, pullback origin C at 120.
    let saved = anchors(&[100.0, 150.0, 120.0]);
    let expected = [170.0, 200.9, 250.9];
    let scale = crate::chart::PriceScale::from_range(0.0, 1000.0, 0.0, 1000.0);
    let ctxt = context(&payload, &saved, &scale, false, false);
    let Anchors { a, b, c } = anchor_prices(&payload, &ctxt).expect("three anchors still load");
    assert!(close(c, 120.0), "the saved origin is kept: {c}");
    for (level, want) in payload.levels.iter().zip(expected) {
        let price = level_price(payload.kind, false, a, b, c, level.ratio).unwrap();
        assert!(close(price, want), "{}: {price} vs {want}", level.ratio);
    }

    // And the painted level lines sit at those prices.
    let points: Vec<Px> = saved
        .iter()
        .enumerate()
        .map(|(index, anchor)| pos2(100.0 * (index as f32 + 1.0), scale.y(anchor.price)))
        .collect();
    let chart = PxRect::from_min_max(pos2(0.0, 0.0), pos2(1000.0, 1000.0));
    let mut scene = MarkScene::default();
    paint(&mut scene, chart, DrawingStyle::default(), &points, &ctxt);
    let level_ys: Vec<f32> = scene
        .shapes
        .iter()
        .filter_map(|shape| match shape {
            MarkShape::Line { from, to, .. } if (from.y - to.y).abs() < f32::EPSILON => {
                Some(from.y)
            }
            _ => None,
        })
        .collect();
    let want_ys: Vec<f32> = expected.iter().map(|&price| scale.y(price)).collect();
    assert_eq!(level_ys, want_ys);

    // Unselected, it shows its A-B leg and two dots like a new one; the
    // B-C guide stays a selection affordance, as it always was.
    let (dashed, dots) = guides_and_dots(&scene);
    assert_eq!(dashed, vec![points[..2].to_vec()]);
    assert_eq!(dots.len(), 2);
}

fn guides_and_dots(scene: &MarkScene) -> (Vec<Vec<Px>>, Vec<(Px, f32)>) {
    let mut dashed = Vec::new();
    let mut dots = Vec::new();
    for shape in &scene.shapes {
        match shape {
            MarkShape::DashedLine {
                points, dash_px, ..
            } if (*dash_px - GUIDE_DASH_PX).abs() < f32::EPSILON => dashed.push(points.clone()),
            MarkShape::Circle {
                center, radius_px, ..
            } => dots.push((*center, *radius_px)),
            _ => {}
        }
    }
    (dashed, dots)
}

/// An extension's levels start past B, so without its leg the move they
/// measure is gone the moment it is deselected. Both anchors and the
/// dashed A-B guide stay painted, selected or not; the halo pass and a
/// retracement are untouched.
#[test]
fn an_unselected_extension_paints_both_anchors_and_its_dashed_leg() {
    let scale = crate::chart::PriceScale::from_range(0.0, 1000.0, 0.0, 1000.0);
    let chart = PxRect::from_min_max(pos2(0.0, 0.0), pos2(1000.0, 1000.0));
    let placed = anchors(&[100.0, 150.0]);
    let points = [pos2(200.0, scale.y(100.0)), pos2(400.0, scale.y(150.0))];
    let extension = FibPayload::new(FibKind::Extension);

    for selected in [false, true] {
        let mut scene = MarkScene::default();
        let ctxt = context(&extension, &placed, &scale, selected, false);
        paint(&mut scene, chart, DrawingStyle::default(), &points, &ctxt);
        let (dashed, dots) = guides_and_dots(&scene);
        assert_eq!(dashed, vec![points.to_vec()], "selected = {selected}");
        assert_eq!(
            dots,
            points
                .iter()
                .map(|point| (*point, SELECTED_ANCHOR_RADIUS_PX))
                .collect::<Vec<_>>(),
            "selected = {selected}"
        );
    }

    let mut halo = MarkScene::default();
    let ctxt = context(&extension, &placed, &scale, true, true);
    paint(&mut halo, chart, DrawingStyle::default(), &points, &ctxt);
    assert_eq!(guides_and_dots(&halo), (Vec::new(), Vec::new()));

    let retracement = FibPayload::new(FibKind::Retracement);
    let mut scene = MarkScene::default();
    let ctxt = context(&retracement, &placed, &scale, false, false);
    paint(&mut scene, chart, DrawingStyle::default(), &points, &ctxt);
    assert_eq!(
        guides_and_dots(&scene),
        (Vec::new(), Vec::new()),
        "an unselected retracement paints no guide"
    );
}
