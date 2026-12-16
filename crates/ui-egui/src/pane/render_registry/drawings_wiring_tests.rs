//! The one wiring test of the drawing scenes: what each paints is frozen
//! headlessly (`quantick_drawings`' `prims_tests` and `tests/scene_golden/`);
//! this holds the window's fonts and the scene painter to it. A tool sizes its
//! labels with [`TextFonts`], and the scene painter must set them at that
//! size and anchor them there, or plates and tags drift off their words.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unreachable
)]
use crate::panel_test_support::TestPass as _;

use eframe::egui;
use quantick_appearance::PremultipliedRgba;
use quantick_drawings::text::{TextAppearance, TextFormat};
use quantick_drawings::{Align, Align2, FontSpec, MarkShape, Px, TextMetrics};

use super::{TextFonts, paint_scene};
use quantick_drawings::MarkScene;

#[test]
fn drawing_text_is_painted_at_the_size_text_fonts_measured() {
    let ink = PremultipliedRgba::from_rgb(71, 92, 123);
    let note = TextFormat {
        font: FontSpec::proportional(14.0),
        appearance: TextAppearance {
            wrap_width_px: Some(120.0),
            ..TextAppearance::default()
        },
    };
    let label = FontSpec::monospace(11.0);
    let fixtures = [
        MarkShape::NoteText {
            at: Px::new(40.0, 40.0),
            text: "Absorption at the low\nheld twice".into(),
            format: note,
            color: ink,
        },
        MarkShape::Text {
            at: Px::new(340.0, 210.0),
            anchor: Align2([Align::Center, Align::Max]),
            text: "Target 110.50".into(),
            font: label,
            color: ink,
            on_plate: true,
        },
    ];
    for shape in fixtures {
        let (at, anchor) = match &shape {
            MarkShape::NoteText { at, .. } => (*at, Align2([Align::Min, Align::Min])),
            MarkShape::Text { at, anchor, .. } => (*at, *anchor),
            other => unreachable!("only text fixtures: {other:?}"),
        };
        let mut measured = None;
        let output = egui::Context::default().test_pass(egui::RawInput::default(), |ctx| {
            let fonts = TextFonts(ctx);
            measured = Some(match &shape {
                MarkShape::NoteText { text, format, .. } => fonts.note_size(text, *format),
                MarkShape::Text { text, font, .. } => fonts.size(text, *font),
                other => unreachable!("only text fixtures: {other:?}"),
            });
            let mut scene = MarkScene::default();
            scene.add(shape.clone());
            let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("measure"));
            paint_scene(&ctx.layer_painter(layer), &scene);
        });
        let measured = measured.expect("measured in the frame");
        let (pos, painted) = output
            .shapes
            .into_iter()
            .find_map(|clipped| match clipped.shape {
                egui::Shape::Text(text) => Some((text.pos, text.galley.size())),
                _ => None,
            })
            .expect("text fixtures paint text");
        assert_eq!(
            (measured.x, measured.y),
            (painted.x, painted.y),
            "{shape:?}"
        );
        let corner = anchor.anchor_size(at, measured).min;
        assert_eq!((pos.x, pos.y), (corner.x, corner.y), "{shape:?}");
    }
}
