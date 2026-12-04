//! The renderer contract of the drawing scenes: through [`super::paint_scene`],
//! the window's one drawings renderer, each [`MarkShape`] variant becomes
//! exactly the egui shapes `drawings_scene_golden.txt` beside this file
//! records, text set in the window's real fonts.
//!
//! How each tool looks is not recorded here: the drawings crate freezes every
//! tool's scene (`crates/drawings/tests/scene_golden/`), so a look change
//! re-records only there. A difference here is a renderer change.
//!
//! Setting `QUANTICK_BLESS_DRAWINGS_GOLDEN` rewrites the file.

use std::fmt::Write as _;

use eframe::egui;
use quantick_appearance::PremultipliedRgba;
use quantick_drawings::text::{TextAppearance, TextFormat};
use quantick_drawings::{Align, Align2, FontSpec, MarkShape, Px, Stroke, TextMetrics};

use super::{TextFonts, paint_scene};
use crate::drawings::{MarkScene, px_rect};

const GOLDEN_FILE: &str = "src/pane/render_registry/drawings_scene_golden.txt";

const CHART: egui::Rect = egui::Rect {
    min: egui::pos2(0.0, 0.0),
    max: egui::pos2(500.0, 300.0),
};

/// The golden's heading for each variant, indexed by [`variant`].
const VARIANTS: [&str; 7] = [
    "NoteText",
    "Line",
    "Path",
    "DashedLine",
    "Rect",
    "Circle",
    "Text",
];

/// The variant a fixture stands for. The match has no wildcard: a new
/// [`MarkShape`] variant fails to compile here until it has a heading and a
/// fixture.
fn variant(shape: &MarkShape) -> usize {
    match shape {
        MarkShape::NoteText { .. } => 0,
        MarkShape::Line { .. } => 1,
        MarkShape::Path { .. } => 2,
        MarkShape::DashedLine { .. } => 3,
        MarkShape::Rect { .. } => 4,
        MarkShape::Circle { .. } => 5,
        MarkShape::Text { .. } => 6,
    }
}

/// One shape per [`MarkShape`] variant, in [`VARIANTS`] order.
fn fixtures() -> Vec<MarkShape> {
    let ink = PremultipliedRgba::from_rgb(71, 92, 123);
    let fill = PremultipliedRgba::from_premultiplied([20, 30, 40, 80]);
    let stroke = Stroke::new(2.0, ink);
    vec![
        MarkShape::NoteText {
            at: Px::new(40.0, 40.0),
            text: "Absorption at the low\nheld twice".into(),
            format: TextFormat {
                font: FontSpec::proportional(14.0),
                appearance: TextAppearance {
                    wrap_width_px: Some(120.0),
                    ..TextAppearance::default()
                },
            },
            color: ink,
        },
        MarkShape::Line {
            from: Px::new(140.0, 90.0),
            to: Px::new(340.0, 210.0),
            stroke,
        },
        MarkShape::Path {
            points: vec![
                Px::new(140.0, 90.0),
                Px::new(340.0, 210.0),
                Px::new(260.0, 250.0),
            ],
            closed: true,
            fill,
            stroke,
        },
        MarkShape::DashedLine {
            points: vec![
                Px::new(100.0, 100.0),
                Px::new(170.0, 110.0),
                Px::new(240.0, 140.0),
            ],
            stroke,
            dash_px: 6.0,
            gap_px: 4.0,
        },
        MarkShape::Rect {
            rect: px_rect(egui::Rect::from_min_max(
                egui::pos2(140.0, 90.0),
                egui::pos2(340.0, 210.0),
            ))
            .into(),
            rounding_px: 3.0,
            fill,
            stroke,
        },
        MarkShape::Circle {
            center: Px::new(260.0, 150.0),
            radius_px: 40.0,
            fill,
            stroke,
        },
        MarkShape::Text {
            at: Px::new(340.0, 210.0),
            anchor: Align2([Align::Center, Align::Max]),
            text: "Target 110.50".into(),
            font: FontSpec::monospace(11.0),
            color: ink,
            on_plate: false,
        },
    ]
}

/// Paint `scene` the way a chart band does: through a painter clipped to
/// the band.
fn paint(scene: &MarkScene) -> Vec<egui::epaint::ClippedShape> {
    let ctx = egui::Context::default();
    let input = egui::RawInput {
        screen_rect: Some(CHART),
        ..Default::default()
    };
    ctx.run(input, |ctx| {
        let painter = ctx
            .layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::new("drawings-scene-golden"),
            ))
            .with_clip_rect(CHART);
        paint_scene(&painter, scene);
    })
    .shapes
}

fn single(shape: MarkShape) -> MarkScene {
    let mut scene = MarkScene::default();
    scene.add(shape);
    scene
}

fn describe(out: &mut String, depth: usize, shape: &egui::Shape) {
    let indent = "  ".repeat(depth);
    match shape {
        egui::Shape::Vec(shapes) => {
            let _ = writeln!(out, "{indent}Vec");
            for inner in shapes {
                describe(out, depth + 1, inner);
            }
        }
        egui::Shape::Text(text) => {
            let _ = writeln!(
                out,
                "{indent}Text pos={:?} rect={:?} fallback={:?} override={:?} opacity={:?} \
                 angle={:?} underline={:?} job={:?}",
                text.pos,
                text.galley.rect,
                text.fallback_color,
                text.override_text_color,
                text.opacity_factor,
                text.angle,
                text.underline,
                text.galley.job,
            );
        }
        other => {
            let _ = writeln!(out, "{indent}{other:?}");
        }
    }
}

fn record() -> String {
    let mut out = String::new();
    for shape in fixtures() {
        let _ = writeln!(out, "## {}", VARIANTS[variant(&shape)]);
        for clipped in paint(&single(shape)) {
            let _ = writeln!(out, "clip={:?}", clipped.clip_rect);
            describe(&mut out, 1, &clipped.shape);
        }
    }
    out
}

/// Every [`MarkShape`] variant has a fixture, and each paints exactly the
/// egui shapes the golden records.
#[test]
fn drawings_scene_golden() {
    let covered: Vec<usize> = fixtures().iter().map(variant).collect();
    assert_eq!(
        covered,
        (0..VARIANTS.len()).collect::<Vec<_>>(),
        "one fixture per variant, in heading order"
    );
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(GOLDEN_FILE);
    let recorded = record();
    if std::env::var_os("QUANTICK_BLESS_DRAWINGS_GOLDEN").is_some() {
        std::fs::write(&path, &recorded).expect("write the drawings golden");
    }
    let golden = std::fs::read_to_string(&path)
        .expect("the drawings golden is recorded")
        .replace("\r\n", "\n");
    if golden != recorded {
        let first = golden
            .lines()
            .zip(recorded.lines())
            .position(|(left, right)| left != right)
            .unwrap_or_else(|| golden.lines().count().min(recorded.lines().count()));
        panic!(
            "drawing shapes differ from the golden at line {}:\n golden: {:?}\n painted: {:?}",
            first + 1,
            golden.lines().nth(first),
            recorded.lines().nth(first),
        );
    }
}

/// What [`TextFonts`] measures for a text fixture; `None` for geometry.
fn measure(fonts: &TextFonts<'_>, shape: &MarkShape) -> Option<Px> {
    match shape {
        MarkShape::NoteText { text, format, .. } => Some(fonts.note_size(text, *format)),
        MarkShape::Text { text, font, .. } => Some(fonts.size(text, *font)),
        MarkShape::Line { .. }
        | MarkShape::Path { .. }
        | MarkShape::DashedLine { .. }
        | MarkShape::Rect { .. }
        | MarkShape::Circle { .. } => None,
    }
}

/// A tool sizes its labels with [`TextFonts`]; the renderer must set them at
/// that size, or plates and tags drift off their words.
#[test]
fn drawings_scene_golden_text_fonts_measure_what_is_painted() {
    for shape in fixtures() {
        let mut measured = None;
        let output = egui::Context::default().run(egui::RawInput::default(), |ctx| {
            measured = measure(&TextFonts(ctx), &shape);
            paint_scene(
                &ctx.layer_painter(egui::LayerId::new(
                    egui::Order::Foreground,
                    egui::Id::new("measure"),
                )),
                &single(shape.clone()),
            );
        });
        let Some(measured) = measured else {
            continue;
        };
        let painted = output
            .shapes
            .into_iter()
            .find_map(|clipped| match clipped.shape {
                egui::Shape::Text(text) => Some(text.galley.size()),
                _ => None,
            })
            .expect("text fixtures paint text");
        assert_eq!(
            (measured.x, measured.y),
            (painted.x, painted.y),
            "{}",
            VARIANTS[variant(&shape)]
        );
    }
}

/// Where the theme backs labels, text keeps its authored ink and a local
/// backing supplies the missing contrast; where it paints none (Light's
/// paper), the text is bare and its hue is shaded until it reads.
#[cfg(test)]
#[test]
fn drawing_text_and_forms_remain_readable() {
    use quantick_appearance::{Appearance, PremultipliedRgba, contrast};
    for source in [quantick_appearance::LIGHT, quantick_appearance::DARK] {
        for bookmap in [false, true] {
            let ctx = egui::Context::default();
            let mut appearance = Appearance::default();
            appearance.apply(source).unwrap();
            crate::theme::sync(&ctx, &appearance);
            let palette = if bookmap {
                crate::theme::bookmap(&ctx)
            } else {
                crate::theme::get(&ctx)
            };
            let _scope = crate::theme::scope(&ctx, palette.clone());
            for color in [
                palette.color(quantick_appearance::Token::DrawingDefault),
                egui::Color32::from_rgb(181, 131, 43),
                egui::Color32::from_rgb(20, 30, 45),
            ] {
                let mut scene = MarkScene::default();
                scene.shapes.push(quantick_drawings::MarkShape::Text {
                    at: Px::new(100.0, 100.0),
                    anchor: quantick_drawings::Align2([
                        quantick_drawings::Align::Min,
                        quantick_drawings::Align::Min,
                    ]),
                    text: "Light audit annotation".into(),
                    font: quantick_drawings::FontSpec {
                        family: quantick_drawings::FontFamily::Proportional,
                        size_px: 12.0,
                    },
                    color: PremultipliedRgba::from_premultiplied(color.to_array()),
                    on_plate: false,
                });
                let output = ctx.run(egui::RawInput::default(), |ctx| {
                    paint_scene(
                        &ctx.layer_painter(egui::LayerId::new(
                            egui::Order::Foreground,
                            egui::Id::new("annotation"),
                        )),
                        &scene,
                    );
                });
                let text = output
                    .shapes
                    .iter()
                    .find_map(|shape| {
                        if let egui::Shape::Text(text) = &shape.shape {
                            Some(text)
                        } else {
                            None
                        }
                    })
                    .expect("annotation text");
                let ink = text.galley.job.sections[0].format.color;
                let plates = palette.resolved.drawing_label_plates;
                if plates {
                    assert_eq!(ink, color, "authored ink is preserved");
                }
                let backing = output.shapes.iter().find_map(|shape| {
                    if let egui::Shape::Rect(rect) = &shape.shape {
                        Some(rect)
                    } else {
                        None
                    }
                });
                if palette.resolved.dark {
                    assert!(backing.is_none(), "Dark and Bookmap paint are preserved");
                } else if !plates {
                    assert!(backing.is_none(), "bare labels have no backing");
                    let rgba =
                        |c: egui::Color32| PremultipliedRgba::from_premultiplied(c.to_array());
                    assert!(
                        contrast::contrast_ratio(rgba(ink), rgba(palette.canvas())) >= 4.5,
                        "bare text reads on the canvas"
                    );
                } else {
                    let background = backing.map_or(palette.canvas(), |rect| {
                        assert!(
                            rect.rect
                                .contains_rect(text.galley.rect.translate(text.pos.to_vec2()))
                        );
                        rect.fill
                    });
                    let rgba =
                        |c: egui::Color32| PremultipliedRgba::from_premultiplied(c.to_array());
                    assert!(
                        contrast::contrast_ratio(rgba(color), rgba(background)) >= 4.5,
                        "text reads on its actual backing"
                    );
                }
            }
        }
    }
}

/// Text on a drawing's own plate keeps the ink it chose against that plate:
/// Light's paper, which shades bare labels to read on the canvas, must not
/// grey a position's white words on its green plate.
#[cfg(test)]
#[test]
fn plate_text_keeps_its_ink_on_light() {
    use quantick_appearance::{Appearance, PremultipliedRgba};
    let ctx = egui::Context::default();
    let mut appearance = Appearance::default();
    appearance.apply(quantick_appearance::LIGHT).unwrap();
    crate::theme::sync(&ctx, &appearance);
    let _scope = crate::theme::scope(&ctx, crate::theme::get(&ctx));
    let mut scene = MarkScene::default();
    scene.plate_text(
        Px::new(100.0, 100.0),
        quantick_drawings::Align2([quantick_drawings::Align::Min, quantick_drawings::Align::Min]),
        "Target 110",
        quantick_drawings::FontSpec {
            family: quantick_drawings::FontFamily::Monospace,
            size_px: 10.0,
        },
        PremultipliedRgba::from_rgb(255, 255, 255),
    );
    let output = ctx.run(egui::RawInput::default(), |ctx| {
        paint_scene(
            &ctx.layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::new("plate"),
            )),
            &scene,
        );
    });
    let ink = output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) => Some(text.galley.job.sections[0].format.color),
            _ => None,
        })
        .expect("plate text");
    assert_eq!(ink, egui::Color32::WHITE);
    assert!(
        !output
            .shapes
            .iter()
            .any(|shape| matches!(shape.shape, egui::Shape::Rect(_))),
        "the drawing painted its own plate; no backing is added"
    );
}
