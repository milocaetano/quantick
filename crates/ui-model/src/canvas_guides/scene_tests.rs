//! Golden paint lists of the drop overlay a held chart shows, one line per
//! prim as its `Debug` reads. Text is measured by a fake that sets each
//! character half an em wide and a line one em tall.
use super::*;

struct FixedMeasure;

impl TextMeasure for FixedMeasure {
    fn measure(&self, text: &str, _font: FontRole, size: f32) -> [f32; 2] {
        [text.chars().count() as f32 * size / 2.0, size]
    }
}

fn lines(prims: &[ScenePrim]) -> Vec<String> {
    prims.iter().map(|prim| format!("{prim:?}")).collect()
}

#[track_caller]
fn golden(prims: &[ScenePrim], expected: &[&str]) {
    let actual = lines(prims);
    assert_eq!(
        actual,
        expected,
        "golden drifted; the scene is now:\n{}",
        actual.join("\n")
    );
}

const AREA: CanvasRect = CanvasRect {
    x: 0.0,
    y: 0.0,
    w: 1000.0,
    h: 600.0,
};

/// One docked chart and a second one held over the canvas at `at`.
fn held_at(at: CanvasPoint) -> Vec<Guide> {
    let mut state = CanvasState::from_preset(canvas::preset("time").unwrap());
    let added = state.add(canvas::PaneKind::Time, AREA).unwrap();
    guides(&state, AREA, added, at)
}

#[test]
fn each_destination_wears_a_zone_a_badge_and_its_mark_and_the_hint_sits_clear() {
    let guides = held_at(CanvasPoint::new(500.0, 300.0));
    let typography = Typography::default();
    let prims = drop_scene(&guides, AREA, None, false, &typography, &FixedMeasure);
    assert_eq!(
        prims.len(),
        13 * 4 + 2,
        "thirteen destinations and the hint"
    );
    golden(
        &prims[..4],
        &[
            "Rect([0.0, 0.0, 64.0, 64.0], 4.0, Token(Accent, 0.06))",
            "Rect([10.0, 10.0, 54.0, 54.0], 5.0, Token(Chrome, 1.0))",
            "RectStroke([10.0, 10.0, 54.0, 54.0], 5.0, Stroke { width: 1.5, ink: Token(Border, 1.0) })",
            "Text(TextRun { at: [32.0, 32.0], text: \"Park\", ink: Token(TextPrimary, 1.0), align: Centre, font: Body, size: 11.0 })",
        ],
    );
    golden(
        &prims[16..20],
        &[
            "Rect([0.0, 64.0, 48.0, 536.0], 4.0, Token(Accent, 0.06))",
            "Rect([2.0, 278.0, 46.0, 322.0], 5.0, Token(Chrome, 1.0))",
            "RectStroke([2.0, 278.0, 46.0, 322.0], 5.0, Stroke { width: 1.5, ink: Token(Border, 1.0) })",
            "Text(TextRun { at: [24.0, 300.0], text: \"\\u{e058}\", ink: Token(TextPrimary, 1.0), align: Centre, font: Body, size: 22.0 })",
        ],
    );
    // The destination under the pointer: the accent, white ink.
    golden(
        &prims[48..],
        &[
            "Rect([478.0, 278.0, 522.0, 322.0], 4.0, Token(Accent, 0.22))",
            "Rect([478.0, 278.0, 522.0, 322.0], 5.0, Token(Accent, 1.0))",
            "RectStroke([478.0, 278.0, 522.0, 322.0], 5.0, Stroke { width: 1.5, ink: Rgba(PremultipliedRgba([255, 255, 255, 255])) })",
            "Text(TextRun { at: [500.0, 300.0], text: \"Swap\", ink: Rgba(PremultipliedRgba([255, 255, 255, 255])), align: Centre, font: Body, size: 11.0 })",
            "Rect([328.0, 509.0, 672.0, 531.0], 11.0, Token(Chrome, 1.0))",
            "Text(TextRun { at: [500.0, 520.0], text: \"Arrows dock · Swap exchanges charts · Elsewhere floats\", ink: Token(TextPrimary, 1.0), align: Centre, font: Body, size: 12.0 })",
        ],
    );
}

/// A theme that doubles the body face leaves the marks at the size they
/// were drawn at: the builder divides by the scale the painter applies.
#[test]
fn marks_keep_their_size_under_a_scaled_body_face() {
    let mut document =
        quantick_appearance::ThemeDocument::parse(quantick_appearance::DARK).unwrap();
    let doubled = quantick_appearance::FontOverride {
        family: None,
        size: Some(FontRole::Body.reference_size() * 2.0),
    };
    document.typography.insert("body".to_owned(), doubled);
    let typography = document.resolve().unwrap().typography;
    let guides = held_at(CanvasPoint::new(500.0, 300.0));
    let prims = drop_scene(&guides, AREA, None, false, &typography, &FixedMeasure);
    let mut sizes: Vec<f32> = prims
        .iter()
        .filter_map(|prim| match prim {
            ScenePrim::Text(run) => Some(run.size),
            _ => None,
        })
        .collect();
    sizes.dedup();
    assert_eq!(sizes.last(), Some(&6.0), "the hint");
    sizes.sort_by(f32::total_cmp);
    sizes.dedup();
    assert_eq!(sizes, [5.5, 6.0, 11.0]);
}

#[test]
fn the_slot_a_drop_fills_is_tinted_more_in_dark() {
    let slot = Some(CanvasRect::new(0.0, 0.0, 500.0, 600.0));
    let typography = Typography::default();
    for (dark, tint) in [(false, 0.3), (true, 0.45)] {
        let prims = drop_scene(&[], AREA, slot, dark, &typography, &FixedMeasure);
        let lines = lines(&prims);
        assert_eq!(
            lines[..2],
            [
                format!("Rect([0.0, 0.0, 500.0, 600.0], 0.0, Token(Accent, {tint}))"),
                "RectStroke([0.0, 0.0, 500.0, 600.0], 0.0, Stroke { width: 1.5, ink: Token(Accent, 1.0) })".to_owned(),
            ],
            "dark {dark}"
        );
    }
}

/// The hint never covers a badge: where it would, it is not drawn.
#[test]
fn the_hint_stays_off_a_badge_under_it() {
    let short = CanvasRect::new(0.0, 0.0, 1000.0, 340.0);
    let mut state = CanvasState::from_preset(canvas::preset("time").unwrap());
    let slot = state.add(canvas::PaneKind::Time, short).unwrap();
    let beside = DockTarget::Beside {
        slot: 0,
        side: Edge::Bottom,
    };
    state.dock(slot, beside).unwrap();
    let added = state.add(canvas::PaneKind::Time, short).unwrap();
    let guides = guides(&state, short, added, CanvasPoint::new(500.0, 255.0));
    let typography = Typography::default();
    let prims = drop_scene(&guides, short, None, false, &typography, &FixedMeasure);
    assert!(!scene_texts(&prims).contains(&DOCK_HINT));
}

fn scene_texts(prims: &[ScenePrim]) -> Vec<&str> {
    quantick_appearance::scene::texts(prims).collect()
}

#[test]
fn arrows_name_their_edge_and_words_name_swap_and_park() {
    let marks = [
        GuideMark::Split(Edge::Left),
        GuideMark::Split(Edge::Right),
        GuideMark::Split(Edge::Top),
        GuideMark::Split(Edge::Bottom),
        GuideMark::Swap,
        GuideMark::Park,
    ];
    let glyphs = marks.map(|mark| mark.glyph());
    assert_eq!(
        glyphs,
        [
            ("\u{e058}", 22.0),
            ("\u{e06c}", 22.0),
            ("\u{e08e}", 22.0),
            ("\u{e03e}", 22.0),
            ("Swap", 11.0),
            ("Park", 11.0),
        ]
    );
}
