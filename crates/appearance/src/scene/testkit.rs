//! What the scene tests share: a text measure a test can work out by hand,
//! and one line per prim, so a golden reads as a list of marks. A builder
//! crate's tests name it through the `test-support` feature.
use super::{FixedRun, Ink, ScenePrim, Stroke, TextMeasure};
use crate::FontRole;

/// Half an em wide per character, one em tall: sizes a test can work out.
pub struct FixedMeasure;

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

fn points(points: &[[f32; 2]]) -> String {
    points
        .iter()
        .map(|p| point(*p))
        .collect::<Vec<_>>()
        .join(" ")
}

fn stroke(line: &Stroke) -> String {
    format!("w{} {}", line.width, ink(line.ink))
}

fn fixed(run: &FixedRun) -> String {
    let font = run.font;
    let style = match (font.bold, font.italic) {
        (false, false) => "",
        (true, false) => " bold",
        (false, true) => " italic",
        (true, true) => " bold italic",
    };
    let wrap = run.wrap.map(|w| format!(" wrap{w}")).unwrap_or_default();
    format!(
        "fixed {:?} {} {:?} {:?}@{}{style}{wrap} {}",
        run.text,
        point(run.at),
        run.align,
        font.family,
        font.size,
        ink(run.ink)
    )
}

/// One line per prim, every number as written.
pub fn describe(prims: &[ScenePrim]) -> Vec<String> {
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
            ScenePrim::Dashed(through, line, dash, gap) => format!(
                "dashed {} w{} {} {dash}/{gap}",
                points(through),
                line.width,
                ink(line.ink)
            ),
            ScenePrim::Line(through, line) => format!("line {} {}", points(through), stroke(line)),
            ScenePrim::OutlinedPolygon(corners, fill, line) => format!(
                "polygon {} {} {}",
                points(corners),
                ink(*fill),
                stroke(line)
            ),
            ScenePrim::OutlinedRect([l, t, r, b], radius, fill, line) => format!(
                "outlined {l},{t} {r},{b} r{radius} {} {}",
                ink(*fill),
                stroke(line)
            ),
            ScenePrim::Ring(centre, radius, line) => {
                format!("ring {} r{radius} {}", point(*centre), stroke(line))
            }
            ScenePrim::OutlinedCircle(centre, radius, fill, line) => format!(
                "disc {} r{radius} {} {}",
                point(*centre),
                ink(*fill),
                stroke(line)
            ),
            ScenePrim::FixedText(run) => fixed(run),
            ScenePrim::RotatedText(run, angle) => format!("rotated({}) {angle}", fixed(run)),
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
            ScenePrim::Plate([l, t, r, b], radii, fill, None) => {
                format!("plate {l},{t} {r},{b} r{radii:?} {}", ink(*fill))
            }
            ScenePrim::Plate([l, t, r, b], radii, fill, Some(line)) => {
                format!(
                    "plate {l},{t} {r},{b} r{radii:?} {} {}",
                    ink(*fill),
                    stroke(line)
                )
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
            ScenePrim::SpanRun(run) => format!(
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

/// Each prim as its `Debug` text, for the goldens that freeze that form.
pub fn lines(prims: &[ScenePrim]) -> Vec<String> {
    prims.iter().map(|prim| format!("{prim:?}")).collect()
}

#[track_caller]
pub fn assert_golden(prims: &[ScenePrim], expected: &[&str]) {
    let actual = describe(prims);
    assert_eq!(
        actual,
        expected,
        "golden drifted; the scene is now:\n{}",
        actual.join("\n")
    );
}
