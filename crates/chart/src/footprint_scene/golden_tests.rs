//! Golden paint lists of [`build_layer`] over fixed ladders: one low-detail, one
//! ladder and one cluster scene. Each pins the prim sequence by kind, the counts
//! per kind and the key coordinates, so a geometry change shows up as a diff of
//! this file and not as a pixel hunt.
use super::*;
use quantick_appearance::ResolvedTheme;
use quantick_appearance::Typography;
use quantick_appearance::scene::testkit::FixedMeasure;
use quantick_engine::{FootprintBuilder, Trade};

fn trade(id: u64, price: i64, quantity: i64, side: Side) -> Trade {
    Trade {
        agg_id: id,
        timestamp_ms: 1_000 + id as i64,
        price: Decimal::from(price),
        quantity: Decimal::from(quantity),
        side,
    }
}

/// Two closed bars on a one-unit grid: the first has a buy imbalance at 104
/// (9 bought against 1 sold one row below), the second is balanced.
fn two_bars() -> Vec<BarFootprint> {
    let mut builder = FootprintBuilder::new(Decimal::ONE, 64);
    let mut bars = Vec::new();
    for (id, price, quantity, side) in [
        (1, 103, 1, Side::Sell),
        (2, 104, 9, Side::Buy),
        (3, 104, 2, Side::Sell),
        (4, 105, 3, Side::Buy),
    ] {
        builder.push(&trade(id, price, quantity, side));
    }
    bars.push(builder.close().expect("first bar traded"));
    for (id, price, quantity, side) in [
        (5, 102, 4, Side::Sell),
        (6, 102, 4, Side::Buy),
        (7, 103, 4, Side::Sell),
        (8, 103, 4, Side::Buy),
    ] {
        builder.push(&trade(id, price, quantity, side));
    }
    bars.push(builder.close().expect("second bar traded"));
    bars
}

/// The paint list of the fixed scene at `style` and `candle_width`.
fn paint(style: FootprintStyle, candle_width: f32) -> Vec<ScenePrim> {
    paint_beside(0.0, style, candle_width)
}

/// [`paint`] beside a layout label `legend_inset` wide.
fn paint_beside(legend_inset: f32, style: FootprintStyle, candle_width: f32) -> Vec<ScenePrim> {
    let theme = ResolvedTheme::default();
    let bars = two_bars();
    let scale = PriceScale::from_range(100.0, 110.0, 0.0, 300.0);
    let slot_width = candle_width * 1.5;
    let x_center = move |slot: usize| 200.0 + slot_width * slot as f32;
    let config = FootprintConfig {
        style,
        imbalance_min_qty: Some(Decimal::ONE),
        ..FootprintConfig::default()
    };
    let frame = LayerFrame {
        chart_rect: FlowRect {
            left: 0.0,
            top: 0.0,
            right: 500.0,
            bottom: 300.0,
        },
        legend_inset,
        scale: &scale,
        footprints: &bars,
        first_state_slot: 0,
        visible: (0, 2),
        partial: None,
        partial_slot: 2,
        x_center: &x_center,
        half: candle_width / 2.0,
        candle_width,
        side_inferred: false,
        depth_visible: false,
        pixels_per_point: 1.0,
        config: &config,
        heat: &theme.footprint_heat,
        text: FootprintText::new(&Typography::default()),
        measure: &FixedMeasure,
        debug: false,
        sink: Sink::default(),
    };
    build_layer(&frame, &mut FootprintLod::default())
}

fn kind(prim: &ScenePrim) -> &'static str {
    match prim {
        ScenePrim::Rect(..) => "rect",
        ScenePrim::RectStroke(..) => "outline",
        ScenePrim::Text(_) => "text",
        ScenePrim::Segment(..) => "segment",
        _ => "other",
    }
}

/// One line per prim: kind, geometry and, for text, the words. Inks are left out:
/// the contrast tests own colour.
fn dump(prims: &[ScenePrim]) -> Vec<String> {
    prims
        .iter()
        .map(|prim| match prim {
            ScenePrim::Rect(b, r, _) => format!("rect {b:?} r{r}"),
            ScenePrim::RectStroke(b, r, s) => format!("outline {b:?} r{r} w{}", s.width),
            ScenePrim::Text(t) => format!("text {:?} {:?} {:?}", t.at, t.align, t.text),
            ScenePrim::Segment(p, s) => format!("segment {p:?} w{}", s.width),
            other => format!("{} {other:?}", kind(other)),
        })
        .collect()
}

/// `[rects, outlines, texts]`.
fn counts(prims: &[ScenePrim]) -> [usize; 3] {
    let of = |wanted| prims.iter().filter(|prim| kind(prim) == wanted).count();
    [of("rect"), of("outline"), of("text")]
}

/// Zoomed out to a 6 px candle the layer paints no cell and no digit: a POC line
/// per bar (a casing stroke under the line) and the legend naming the level.
#[test]
fn a_low_detail_scene_paints_the_poc_lines_and_the_legend() {
    let prims = paint(FootprintStyle::Split, 6.0);
    assert_eq!(
        dump(&prims),
        [
            "segment [[197.0, 165.0], [203.0, 165.0]] w3.5",
            "segment [[197.0, 165.0], [203.0, 165.0]] w1.5",
            "segment [[206.0, 225.0], [212.0, 225.0]] w3.5",
            "segment [[206.0, 225.0], [212.0, 225.0]] w1.5",
            "text [6.0, 283.5] TopLeft \"footprint \u{b7} marks \u{b7} numbers at 6.4\u{d7} this width \u{b7} rows 1 \u{b7} min qty 1\"",
        ]
    );
}

/// The legend line starts after the pane's layout label; nothing else moves.
#[test]
fn the_legend_starts_after_the_layout_label() {
    let mut beside = dump(&paint_beside(80.0, FootprintStyle::Split, 6.0));
    let mut alone = dump(&paint(FootprintStyle::Split, 6.0));
    let (moved, legend) = (beside.pop().unwrap(), alone.pop().unwrap());
    assert_eq!(moved, legend.replace("[6.0,", "[86.0,"));
    assert_eq!(beside, alone);
}

/// The sell|buy ladder at 90 px: per bar a plate and spine, then each row's two
/// numbers with the imbalanced cell washed, the extreme badge and the legend.
#[test]
fn a_ladder_scene_paints_the_plate_rows_badge_and_legend() {
    let prims = paint(FootprintStyle::Ladder, 90.0);
    assert_eq!(counts(&prims), [9, 2, 12]);
    assert_eq!(
        dump(&prims),
        [
            "rect [156.0, 120.0, 244.0, 210.0] r2",
            "segment [[200.0, 120.0], [200.0, 210.0]] w1",
            "text [198.0, 195.0] Right \"1\"",
            "text [202.0, 195.0] Left \"0\"",
            "outline [155.5, 150.5, 244.5, 179.5] r0 w1.5",
            "text [198.0, 165.0] Right \"2\"",
            "rect [201.0, 150.5, 245.0, 179.5] r2",
            "rect [243.0, 150.5, 245.0, 179.5] r0",
            "text [202.0, 165.0] Left \"9\"",
            "text [198.0, 135.0] Right \"0\"",
            "text [202.0, 135.0] Left \"3\"",
            "rect [291.0, 180.0, 379.0, 240.0] r2",
            "segment [[335.0, 180.0], [335.0, 240.0]] w1",
            "outline [290.5, 210.5, 379.5, 239.5] r0 w1.5",
            "text [333.0, 225.0] Right \"4\"",
            "rect [336.0, 210.5, 380.0, 239.5] r2",
            "rect [378.0, 210.5, 380.0, 239.5] r0",
            "text [337.0, 225.0] Left \"4\"",
            "rect [290.0, 180.5, 334.0, 209.5] r2",
            "rect [290.0, 180.5, 292.0, 209.5] r0",
            "text [333.0, 195.0] Right \"4\"",
            "text [337.0, 195.0] Left \"4\"",
            "rect [194.5, 271.5, 205.5, 284.5] r2",
            "text [197.5, 273.0] TopLeft \"9\"",
            "text [6.0, 283.5] TopLeft \"footprint \u{b7} sell|buy \u{b7} rows 1 \u{b7} min qty 1\"",
        ]
    );
}

/// The boxed cluster at 160 px: per bar a box and three cells per row, each with
/// its bevel faces and number, the imbalanced cell outlined.
#[test]
fn a_cluster_scene_paints_three_boxed_columns_per_row() {
    let prims = paint(FootprintStyle::Cluster, 160.0);
    assert_eq!(prims.len(), 72);
    assert_eq!(counts(&prims), [48, 9, 15]);
    let lines = dump(&prims);
    // The first bar's box: fill, then its outline, at the bar's x and the rows' y.
    assert_eq!(lines[0], "rect [134.0, 120.0, 279.0, 210.0] r2");
    assert_eq!(lines[1], "outline [134.0, 120.0, 279.0, 210.0] r2 w1");
    // Row 104 of bar one, bid | ask | total: 2, 9 (imbalanced, outlined), 11.
    assert!(lines.contains(&"outline [184.5, 150.5, 228.5, 179.5] r0 w1.5".to_owned()));
    for number in [
        "158.5, 165.0] Centre \"2\"",
        "206.5, 165.0] Centre \"9\"",
        "254.5, 165.0] Centre \"11\"",
    ] {
        let wanted = format!("text [{number}");
        assert!(lines.contains(&wanted), "{wanted}");
    }
    // Bar two's box starts one slot later.
    assert!(lines.contains(&"rect [374.0, 180.0, 519.0, 240.0] r2".to_owned()));
    assert_eq!(lines[lines.len() - 2], "text [197.5, 273.0] TopLeft \"9\"");
    assert_eq!(
        lines[lines.len() - 1],
        "text [6.0, 283.5] TopLeft \"footprint \u{b7} bid\u{d7}ask|total \u{b7} rows 1 \u{b7} min qty 1 \u{b7} heat: cell volume vs the screen\""
    );
}
