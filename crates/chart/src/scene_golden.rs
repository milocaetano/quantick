//! What the scene goldens share: a text measure a test can work out by hand,
//! and one line per prim, so a golden reads as a list of marks.
use quantick_appearance::FontRole;
use quantick_appearance::scene::{Ink, ScenePrim, TextMeasure};

/// Half an em wide per character, one em tall: sizes a test can work out.
pub(crate) struct FixedMeasure;

impl TextMeasure for FixedMeasure {
    fn measure(&self, text: &str, _font: FontRole, size: f32) -> [f32; 2] {
        [text.chars().count() as f32 * size / 2.0, size]
    }
}

fn ink(ink: Ink) -> String {
    match ink {
        Ink::Token(token, opacity) => format!("{token:?}*{opacity}"),
        Ink::Rgba(rgba) => {
            let [r, g, b, a] = rgba.to_array();
            format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
        }
    }
}

fn point([x, y]: [f32; 2]) -> String {
    format!("{x},{y}")
}

/// One line per prim, every number as written.
pub(crate) fn describe(prims: &[ScenePrim]) -> Vec<String> {
    prims
        .iter()
        .map(|prim| match prim {
            ScenePrim::Segment([from, to], line) => format!(
                "segment {} {} w{} {}",
                point(*from),
                point(*to),
                line.width,
                ink(line.ink)
            ),
            ScenePrim::Dashed(points, line, dash, gap) => format!(
                "dashed {} w{} {} {dash}/{gap}",
                points
                    .iter()
                    .map(|p| point(*p))
                    .collect::<Vec<_>>()
                    .join(" "),
                line.width,
                ink(line.ink)
            ),
            ScenePrim::Rect([l, t, r, b], radius, fill) => {
                format!("rect {l},{t} {r},{b} r{radius} {}", ink(*fill))
            }
            ScenePrim::RectStroke([l, t, r, b], radius, line) => format!(
                "outline {l},{t} {r},{b} r{radius} w{} {}",
                line.width,
                ink(line.ink)
            ),
            ScenePrim::Circle(centre, radius, fill) => {
                format!("circle {} r{radius} {}", point(*centre), ink(*fill))
            }
            ScenePrim::Text(run) => format!(
                "text {:?} {} {:?} {:?}@{} {}",
                run.text,
                point(run.at),
                run.align,
                run.font,
                run.size,
                ink(run.ink)
            ),
            ScenePrim::CornerRect([l, t, r, b], radii, fill) => {
                format!("rect {l},{t} {r},{b} r{radii:?} {}", ink(*fill))
            }
            ScenePrim::Polygon(points, fill) => format!(
                "polygon {} {}",
                points
                    .iter()
                    .map(|p| point(*p))
                    .collect::<Vec<_>>()
                    .join(" "),
                ink(*fill)
            ),
            ScenePrim::Spans(run) => format!(
                "spans {} {} {:?} {:?}@{}",
                run.spans
                    .iter()
                    .map(|(text, fill)| format!("{text:?}:{}", ink(*fill)))
                    .collect::<Vec<_>>()
                    .join(" "),
                point(run.at),
                run.align,
                run.font,
                run.size
            ),
            other => format!("{other:?}"),
        })
        .collect()
}

#[track_caller]
pub(crate) fn assert_golden(prims: &[ScenePrim], expected: &[&str]) {
    let actual = describe(prims);
    assert_eq!(
        actual,
        expected,
        "golden drifted; the scene is now:\n{}",
        actual.join("\n")
    );
}
