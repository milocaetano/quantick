//! The paint a [`MarkScene`] hands the window's scene painter: one prim per
//! shape, in order, and bare text inked and backed for the canvas it lands on.
//! How each tool looks is frozen in `tests/scene_golden/`; a difference here
//! is a renderer change.

use quantick_appearance::scene::testkit::assert_golden;
use quantick_appearance::scene::{Align as SceneAlign, Ink, ScenePrim};
use quantick_appearance::{PremultipliedRgba, ResolvedTheme, Token, contrast};

use crate::text::{TextAppearance, TextFormat};
use crate::{
    Align, Align2, FontSpec, MarkScene, MarkShape, Px, PxRect, Stroke, TRANSPARENT, TextMetrics,
};

/// Half an em wide per character, one em tall: sizes a test can work out.
struct HalfEm;

impl TextMetrics for HalfEm {
    fn size(&self, text: &str, font: FontSpec) -> Px {
        Px::new(
            text.chars().count() as f32 * font.size_px / 2.0,
            font.size_px,
        )
    }
    fn note_size(&self, text: &str, format: TextFormat) -> Px {
        self.size(text, format.font)
    }
}

const INK: PremultipliedRgba = PremultipliedRgba::from_rgb(71, 92, 123);
const FILL: PremultipliedRgba = PremultipliedRgba::from_premultiplied([20, 30, 40, 80]);

/// The golden's heading for each variant: the match has no wildcard, so a new
/// [`MarkShape`] fails to compile here until it has a fixture.
fn variant(shape: &MarkShape) -> &'static str {
    match shape {
        MarkShape::NoteText { .. } => "NoteText",
        MarkShape::Line { .. } => "Line",
        MarkShape::Path { .. } => "Path",
        MarkShape::DashedLine { .. } => "DashedLine",
        MarkShape::Rect { .. } => "Rect",
        MarkShape::Circle { .. } => "Circle",
        MarkShape::Text { .. } => "Text",
    }
}

fn scene() -> MarkScene {
    let stroke = Stroke::new(2.0, INK);
    let corners = vec![
        Px::new(140.0, 90.0),
        Px::new(340.0, 210.0),
        Px::new(260.0, 250.0),
    ];
    let mut scene = MarkScene::default();
    scene.add(MarkShape::NoteText {
        at: Px::new(40.0, 40.0),
        text: "Absorption at the low".into(),
        format: TextFormat {
            font: FontSpec::proportional(14.0),
            appearance: TextAppearance {
                bold: true,
                wrap_width_px: Some(120.0),
                ..TextAppearance::default()
            },
        },
        color: INK,
    });
    scene.line_segment([Px::new(140.0, 90.0), Px::new(340.0, 210.0)], stroke);
    scene.add(MarkShape::convex_polygon(corners.clone(), FILL, stroke));
    scene.add(MarkShape::line(corners, stroke));
    scene.add(MarkShape::dashed_line(
        &[Px::new(100.0, 100.0), Px::new(170.0, 110.0)],
        stroke,
        6.0,
        4.0,
    ));
    let rect = PxRect::from_min_max(Px::new(140.0, 90.0), Px::new(340.0, 210.0));
    scene.rect_filled(rect, 3.0, FILL);
    scene.rect_stroke(rect, 3.0, stroke);
    scene.add(MarkShape::Rect {
        rect: rect.into(),
        rounding_px: 3.0,
        fill: FILL,
        stroke,
    });
    let centre = Px::new(260.0, 150.0);
    scene.circle_filled(centre, 40.0, FILL);
    scene.circle_stroke(centre, 40.0, stroke);
    scene.add(MarkShape::Circle {
        center: centre,
        radius_px: 40.0,
        fill: FILL,
        stroke,
    });
    scene.plate_text(
        Px::new(340.0, 210.0),
        Align2([Align::Center, Align::Max]),
        "Target 110.50",
        FontSpec::monospace(11.0),
        INK,
    );
    scene
}

/// Every shape becomes exactly one prim, in order, every colour fixed bytes
/// (bare text adds a backing only where it is too faint, never on Dark);
/// a rect or circle that is both filled and outlined stays one shape, so the
/// fill's edge still blends into its outline.
#[test]
fn every_shape_paints_as_one_prim_in_order_on_dark() {
    let scene = scene();
    let kinds: Vec<_> = scene.shapes.iter().map(variant).collect();
    assert_eq!(
        kinds,
        [
            "NoteText",
            "Line",
            "Path",
            "Path",
            "DashedLine",
            "Rect",
            "Rect",
            "Rect",
            "Circle",
            "Circle",
            "Circle",
            "Text"
        ]
    );
    assert_golden(
        &scene.prims(ResolvedTheme::bundled_dark(), &HalfEm),
        &[
            "fixed \"Absorption at the low\" 40,40 TopLeft Proportional@14 bold wrap120 #475c7bff",
            "segment 140,90 340,210 w2 #475c7bff",
            "polygon 140,90 340,210 260,250 #141e2850 w2 #475c7bff",
            "line 140,90 340,210 260,250 w2 #475c7bff",
            "dashed 100,100 170,110 w2 #475c7bff 6/4",
            "rect 140,90 340,210 r3 #141e2850",
            "outline 140,90 340,210 r3 w2 #475c7bff",
            "plate 140,90 340,210 r[3.0, 3.0, 3.0, 3.0] #141e2850 w2 #475c7bff",
            "circle 260,150 r40 #141e2850",
            "ring 260,150 r40 w2 #475c7bff",
            "disc 260,150 r40 #141e2850 w2 #475c7bff",
            "fixed \"Target 110.50\" 340,210 BottomCentre Monospace@11 #475c7bff",
        ],
    );
}

/// Each of a label's nine anchors lands on the matching scene anchor.
#[test]
fn every_label_anchor_keeps_its_corner() {
    let mut scene = MarkScene::default();
    for y in [Align::Min, Align::Center, Align::Max] {
        for x in [Align::Min, Align::Center, Align::Max] {
            scene.plate_text(
                Px::new(0.0, 0.0),
                Align2([x, y]),
                "x",
                FontSpec::monospace(10.0),
                INK,
            );
        }
    }
    let aligns: Vec<_> = scene
        .prims(ResolvedTheme::bundled_dark(), &HalfEm)
        .into_iter()
        .map(|prim| match prim {
            ScenePrim::FixedText(run) => run.align,
            other => panic!("only text: {other:?}"),
        })
        .collect();
    use SceneAlign::*;
    assert_eq!(
        aligns,
        [
            TopLeft,
            TopCentre,
            TopRight,
            Left,
            Centre,
            Right,
            BottomLeft,
            BottomCentre,
            BottomRight
        ]
    );
}

fn bare(color: PremultipliedRgba) -> MarkScene {
    let mut scene = MarkScene::default();
    scene.text(
        Px::new(100.0, 100.0),
        Align2([Align::Center, Align::Center]),
        "Light audit annotation",
        FontSpec::proportional(12.0),
        color,
    );
    scene
}

/// A Light surface that backs its labels: the theme the backing serves.
fn plated_light() -> ResolvedTheme {
    let mut theme = ResolvedTheme::bundled(false).clone();
    theme.drawing_label_plates = true;
    theme
}

/// Low-contrast bare text on a plated Light surface keeps its ink and gets
/// a backing two pixels past its measured words, corners rounded by two.
#[test]
fn a_plated_light_surface_backs_faint_bare_text_around_its_words() {
    let faint = PremultipliedRgba::from_rgb(230, 230, 230);
    assert_golden(
        &bare(faint).prims(&plated_light(), &HalfEm),
        &[
            "rect 32,92 168,108 r2 #000000ff",
            "fixed \"Light audit annotation\" 100,100 Centre Proportional@12 #e6e6e6ff",
        ],
    );
}

/// Where a theme backs labels, text keeps its authored ink and a backing
/// supplies the missing contrast; where it paints none (Light's paper), the
/// text is bare and its hue is shaded until it reads. Dark paints as authored.
#[test]
fn drawing_text_reads_on_every_bundled_surface() {
    let plated = plated_light();
    let themes = [
        ResolvedTheme::bundled(false),
        ResolvedTheme::bundled(false).bookmap(),
        ResolvedTheme::bundled_dark(),
        ResolvedTheme::bundled_dark().bookmap(),
        &plated,
    ];
    for theme in themes {
        let canvas = theme.color(Token::Canvas);
        for color in [
            theme.color(Token::DrawingDefault),
            PremultipliedRgba::from_rgb(181, 131, 43),
            PremultipliedRgba::from_rgb(20, 30, 45),
        ] {
            let prims = bare(color).prims(theme, &HalfEm);
            let ink = prims
                .iter()
                .find_map(|prim| match prim {
                    ScenePrim::FixedText(run) => Some(run.ink),
                    _ => None,
                })
                .expect("the label");
            let backing = prims.iter().find_map(|prim| match prim {
                ScenePrim::Rect(_, _, Ink::Rgba(fill)) => Some(*fill),
                _ => None,
            });
            let Ink::Rgba(ink) = ink else {
                panic!("drawing text is fixed bytes");
            };
            if theme.drawing_label_plates {
                assert_eq!(ink, color, "authored ink is preserved");
            }
            if theme.dark {
                assert_eq!(backing, None, "Dark and Bookmap paint are preserved");
            } else if !theme.drawing_label_plates {
                assert_eq!(backing, None, "bare labels have no backing");
                assert!(
                    contrast::contrast_ratio(ink, canvas) >= 4.5,
                    "bare text reads on the canvas"
                );
            } else {
                let background = backing.unwrap_or(canvas);
                assert!(
                    contrast::contrast_ratio(color, background) >= 4.5,
                    "text reads on its actual backing"
                );
            }
        }
    }
}

/// Text on a drawing's own plate keeps the ink it chose against that plate:
/// Light's paper, which shades bare labels to read on the canvas, must not
/// grey a position's white words on its green plate, nor back them.
#[test]
fn plate_text_keeps_its_ink_on_light() {
    for theme in [ResolvedTheme::bundled(false), &plated_light()] {
        let mut scene = MarkScene::default();
        scene.plate_text(
            Px::new(100.0, 100.0),
            Align2([Align::Min, Align::Min]),
            "Target 110",
            FontSpec::monospace(10.0),
            crate::WHITE,
        );
        assert_golden(
            &scene.prims(theme, &HalfEm),
            &["fixed \"Target 110\" 100,100 TopLeft Monospace@10 #ffffffff"],
        );
    }
}

/// An invisible label is never backed, whatever the theme.
#[test]
fn invisible_text_gets_no_backing() {
    let prims = bare(TRANSPARENT).prims(&plated_light(), &HalfEm);
    assert_eq!(prims.len(), 1, "{prims:?}");
}
