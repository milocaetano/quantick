//! Golden paint list of the drawing composer over fixed drawings: every
//! kind on the candle side, a tape-only drawing and one out of view that
//! paint nothing, and the badge of a script refused three times.

use quantick_appearance::scene::testkit::{FixedMeasure, describe};
use quantick_chart_interaction::viewport::Viewport;
use quantick_indicators::{
    Anchor, Area, DrawStatus, Drawing, ObjectSnapshot, PreviewFrame, Rgba8, Shape, TextAnchor,
    TextSize,
};

use super::*;

const AREA: FlowRect = FlowRect {
    left: 0.0,
    top: 0.0,
    right: 400.0,
    bottom: 200.0,
};

fn at(bar: i64, price: f64) -> Anchor {
    Anchor {
        bar,
        time: bar * 60_000,
        price,
    }
}

fn drawing(key: &str, area: Area, shape: Shape) -> Drawing {
    let kind = match shape {
        Shape::Line { .. } => "line",
        Shape::Box { .. } => "box",
        Shape::Text { .. } => "text",
        Shape::Circle { .. } => "circle",
    };
    Drawing {
        key: key.to_owned(),
        kind,
        area,
        shape,
    }
}

fn snapshot() -> ObjectSnapshot {
    let red = Rgba8::opaque(255, 0, 0);
    let drawings = vec![
        drawing(
            "solid",
            Area::Trail,
            Shape::Line {
                from: at(1, 10.0),
                to: at(3, 20.0),
                color: red,
                width: 2.0,
                dashed: false,
            },
        ),
        drawing(
            "dashed",
            Area::Both,
            Shape::Line {
                from: at(0, 5.0),
                to: at(2, 5.0),
                color: red,
                width: 1.0,
                dashed: true,
            },
        ),
        drawing(
            "zone",
            Area::Trail,
            Shape::Box {
                from: at(1, 30.0),
                to: at(2, 25.0),
                border: red,
                fill: Rgba8::new(255, 0, 0, 51),
            },
        ),
        drawing(
            "note",
            Area::Trail,
            Shape::Text {
                at: at(2, 40.0),
                text: "absorbed".to_owned(),
                color: red,
                size: TextSize::Small,
                anchor: TextAnchor::Above,
            },
        ),
        drawing(
            "ring",
            Area::Both,
            Shape::Circle {
                at: at(3, 15.0),
                radius: 6.0,
                color: red,
                filled: false,
            },
        ),
        drawing(
            "tape only",
            Area::Tape,
            Shape::Circle {
                at: at(3, 15.0),
                radius: 6.0,
                color: red,
                filled: true,
            },
        ),
        drawing(
            "out of view",
            Area::Trail,
            Shape::Circle {
                at: at(40, 15.0),
                radius: 6.0,
                color: red,
                filled: true,
            },
        ),
    ];
    ObjectSnapshot::new(drawings, counted(3, 0))
}

fn counted(refused: u64, replaced: u64) -> DrawStatus {
    DrawStatus {
        kept: 7,
        limit: 500,
        refused,
        replaced,
    }
}

/// The badge's text alone, for a set that drew nothing.
fn badge(refused: u64, replaced: u64) -> Vec<String> {
    let mut view = IndicatorView::fixture(Vec::new(), None);
    view.objects = ObjectSnapshot::new(Vec::new(), counted(refused, replaced));
    paint(&view)
        .into_iter()
        .filter(|line| line.starts_with("text"))
        .collect()
}

fn paint(view: &IndicatorView) -> Vec<String> {
    let viewport = Viewport::default();
    let x = PlotX {
        viewport: &viewport,
        right: 400.0,
        total: 5,
    };
    let y_of = |price: f64| 200.0 - price as f32;
    let frame = ObjectFrame {
        x: &x,
        y_of: &y_of,
        rows: (0, 5),
        area: AREA,
        measure: &FixedMeasure,
    };
    describe(&objects_scene([view], &frame))
}

#[test]
fn every_kind_paints_on_the_trail_and_the_refusals_wear_a_badge() {
    let mut view = IndicatorView::fixture(Vec::new(), None);
    view.objects = snapshot();
    // Slots 0 to 4 centre at x 364 to 396; y is 200 less the price.
    let golden = [
        "segment 372,190 388,180 w2 #ff0000ff",
        "dashed 364,195 380,195 w1 #ff0000ff 4/4",
        "rect 372,170 380,175 r0 #7c000033",
        "outline 372,170 380,175 r0 w1 #ff0000ff",
        "text \"absorbed\" 360,148 TopLeft Body@10 #ff0000ff",
        "ring 388,185 r6 w1 #ff0000ff",
        "rect 6,177 144,194 r3 TagBg*1",
        "text \"test: 3 drawings refused\" 9,180 TopLeft Body@11 Warn*1",
    ];
    let got = paint(&view);
    assert_eq!(got, paint(&view), "the same drawings paint the same list");
    assert_eq!(got, golden);
}

#[test]
fn a_preview_drawing_replaces_the_committed_set_while_the_bar_forms() {
    let mut view = IndicatorView::fixture(Vec::new(), Some(Vec::new()));
    view.objects = snapshot();
    let mut frame = PreviewFrame::new(Vec::new());
    frame.objects = Some(ObjectSnapshot::default());
    view.preview = Some(frame);
    assert!(
        paint(&view).is_empty(),
        "the preview drew nothing and refused nothing"
    );
}

#[test]
fn the_badge_names_the_refused_and_the_replaced_apart() {
    let text = |words: &str| format!("text \"test: {words}\" 9,180 TopLeft Body@11 Warn*1");
    assert!(badge(0, 0).is_empty(), "nothing counted, no badge");
    assert_eq!(badge(1, 0), [text("1 drawing refused")]);
    assert_eq!(badge(0, 1), [text("1 drawing replaced")]);
    assert_eq!(badge(0, 20), [text("20 drawings replaced")]);
    assert_eq!(badge(7, 20), [text("7 drawings refused, 20 replaced")]);
}
