//! A plugin's drawer panel, read from what its script answered: the drawing as
//! scene prims and press areas, and which named calls a press may make.
//!
//! Contract: the script decides everything drawn, in points from the panel's
//! top left. A press answers `{memo, do}`; `do` reaches only the calls
//! [`press_call`] admits, over the plugin's own scripts and the user's own.

use quantick_appearance::scene::TextRun;
use quantick_appearance::scene::{Align, FixedFont, FixedRun, Ink, ScenePrim, Stroke};
use quantick_appearance::{FontFamily, FontRole, PremultipliedRgba, Token};
use quantick_control_handlers::plugin_list::SWITCH_CAPABILITY_ID;
use quantick_control_handlers::plugin_list::settings::FORM_CAPABILITY_ID;
use quantick_control_wire::command::{CommandId, Invoke};
use quantick_control_wire::lock_script::{COUNT, INPUTS, STOP, WATCH};
use quantick_control_wire::script_editor::SCRIPT_EDITOR_CAPABILITY_ID;
use quantick_control_wire::trade_lock::MARK_SET_CAPABILITY_ID;
use quantick_drawings::{FontSpec, TextMetrics};
use quantick_stores::script_library::STRATEGY;
use serde_json::Value;

use crate::error::ModelError;

/// The most shapes of one drawing, and options of one list, that are read.
const MAX_SHAPES: usize = 2_000;
/// The tallest drawing, in points, and how far from its corner a shape reaches.
const MAX_HEIGHT: f32 = 20_000.0;
/// The most length of dashed line in one drawing: the painter makes a shape of
/// every few points of it. Past it a line is drawn whole.
const MAX_DASHED: f32 = 100_000.0;
/// The most points of one polygon.
const MAX_POINTS: usize = 16;
/// The most of a plate's text, or of any text of a mark, that is laid out.
const MAX_TAG_CHARS: usize = 200;
/// The size of a plate's text, in points: the price axis's chips'.
const TAG_SIZE: f32 = 11.0;
/// Room between a plate's text and its edge, across and down.
const TAG_PAD: [f32; 2] = [3.0, 1.0];
/// The id of quantick's own screen that manages plugins; no plugin can have it.
pub const MANAGER: &str = "quantick:plugins";
/// The most plugins with a button of their own on the strip.
const MAX_BUTTONS: usize = 4;

/// A button on the drawer's strip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Button {
    pub id: String,
    pub name: String,
    pub glyph: String,
    /// The plugins behind this one, which then opens no panel of its own.
    pub more: Vec<Button>,
}

/// The strip's buttons: the first of `plugins`, the rest behind one, then the
/// plugin manager's.
#[must_use]
pub fn strip(mut plugins: Vec<Button>) -> Vec<Button> {
    let button = |id: &str, name: &str, glyph: &str, more| Button {
        id: id.to_owned(),
        name: name.to_owned(),
        glyph: glyph.to_owned(),
        more,
    };
    if plugins.len() > MAX_BUTTONS {
        let more = plugins.split_off(MAX_BUTTONS);
        plugins.push(button("", "More plugins", "\u{e1fe}", more));
    }
    plugins.push(button(MANAGER, "Plugins", "\u{e596}", Vec::new()));
    plugins
}

/// `icon` of a plugin's manifest as the glyph of its button, else its `chip`.
#[must_use]
pub fn glyph(icon: &str, chip: char) -> String {
    let glyph = match icon {
        "lock" => "\u{e2fa}",
        "bell" => "\u{e0ce}",
        "chart" => "\u{e150}",
        "clock" => "\u{e19a}",
        "shield" => "\u{e40a}",
        "star" => "\u{e46a}",
        "target" => "\u{e47c}",
        "note" => "\u{e348}",
        _ => return chip.to_string(),
    };
    glyph.to_owned()
}

/// One drawing, ready to paint.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Drawing {
    pub prims: Vec<ScenePrim>,
    pub areas: Vec<Area>,
    pub height: f32,
    /// The shapes left out, by name, each once.
    pub unknown: Vec<String>,
    /// Plates still to be sized to their text, each before the prim at its
    /// index.
    pub(crate) tags: Vec<(usize, Tag)>,
    /// The dashed length so far.
    dashed: f32,
}

/// Text on a plate sized to it. `run.at` is the plate's left or right edge, as
/// `run.align` says, and its middle, or its bottom for a bottom alignment.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Tag {
    run: FixedRun,
    fill: Ink,
    edge: Option<Stroke>,
    /// The lowest the plate reaches: it moves up to stay above.
    floor: f32,
}

impl Tag {
    /// The plate as `[left, top, right, bottom]`, and its text's middle.
    pub(crate) fn bounds(&self, fonts: &dyn TextMetrics) -> ([f32; 4], f32) {
        let font = self.run.font;
        let spec = match font.family {
            FontFamily::Monospace => FontSpec::monospace(font.size),
            FontFamily::Proportional => FontSpec::proportional(font.size),
        };
        let size = fonts.size(&self.run.text, spec);
        let (width, half) = (size.x + 2.0 * TAG_PAD[0], size.y / 2.0 + TAG_PAD[1]);
        let [x, y] = self.run.at;
        let (left, y) = match self.run.align {
            Align::Right => (x - width, y),
            Align::BottomRight => (x - width, y - half),
            Align::BottomLeft => (x, y - half),
            _ => (x, y),
        };
        let border = self.edge.map_or(0.0, |edge| edge.width / 2.0);
        let y = y.min(self.floor - half - border);
        ([left, y - half, left + width, y + half], y)
    }

    /// The plate and the text on it.
    fn prims(&self, fonts: &dyn TextMetrics) -> [ScenePrim; 2] {
        let (bounds, y) = self.bounds(fonts);
        let text = FixedRun {
            at: [bounds[0] + TAG_PAD[0], y],
            align: Align::Left,
            ..self.run.clone()
        };
        let plate = ScenePrim::Plate(bounds, [2.0; 4], self.fill, self.edge);
        [plate, ScenePrim::FixedText(text)]
    }
}

/// A rectangle `[left, top, width, height]` the user acts on.
#[derive(Debug, Clone, PartialEq)]
pub struct Area {
    pub rect: [f32; 4],
    pub id: String,
    pub label: String,
    pub kind: AreaKind,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AreaKind {
    Press,
    /// A text field holding this value.
    Input(String),
    /// A list: the chosen value and every one offered.
    Choice(String, Vec<String>),
}

/// `answer`, a drawing `{shapes, height}`, its text lines `line` high.
#[must_use]
pub fn read(answer: &Value, line: f32) -> Drawing {
    let mut drawing = Drawing {
        height: number(&answer["height"]).map_or(0.0, |h| h.clamp(0.0, MAX_HEIGHT)),
        ..Drawing::default()
    };
    let place = Place::panel(line);
    let shapes = answer["shapes"].as_array().into_iter().flatten();
    for shape in shapes.take(MAX_SHAPES) {
        let parts = shape.as_array().map(Vec::as_slice).unwrap_or_default();
        let name = parts.first().and_then(Value::as_str).unwrap_or("?");
        if drawing.add(name, parts, &place).is_none() && !drawing.unknown.iter().any(|n| n == name)
        {
            drawing.unknown.push(name.to_owned());
        }
    }
    drawing
}

/// Where the shapes of one group stand. An x is a number, from the third of
/// these edges, or `[edge, offset]` where that edge is known.
pub(crate) struct Place<'a> {
    /// `plot`, the plot's left edge; `edge`, its right one; the price axis's
    /// left edge, which a plain number counts from; `end`, its right one.
    pub x: [Option<f32>; 4],
    /// Added to every y.
    pub dy: f32,
    /// The height of a line of text: a `text`'s y is its line's top.
    pub line: f32,
    /// The lowest a plate reaches.
    pub floor: f32,
    /// What `{price}` in a text stands for.
    pub price: Option<&'a str>,
}

impl Place<'_> {
    /// The drawer's: its script is told its width, so no edge is named.
    fn panel(line: f32) -> Self {
        Self {
            x: [None, None, Some(0.0), None],
            dy: 0.0,
            line,
            floor: f32::MAX,
            price: None,
        }
    }

    fn x(&self, value: &Value) -> Option<f32> {
        let (edge, offset) = match value.as_array() {
            Some(pair) => (pair.first()?.as_str()?, pair.get(1)?),
            None => ("", value),
        };
        let edge = match edge {
            "plot" => 0,
            "edge" => 1,
            "" => 2,
            "end" => 3,
            _ => return None,
        };
        Some(self.x[edge]? + near(offset)?)
    }

    fn words(&self, value: &Value) -> String {
        match self.price {
            // Cut first: a mark's text is copied and laid out every frame.
            Some(price) => {
                let words = value.as_str().unwrap_or_default();
                words[..words.floor_char_boundary(MAX_TAG_CHARS)].replace("{price}", price)
            }
            None => words(value),
        }
    }
}

impl Drawing {
    /// Every prim in painting order, each plate sized by `fonts`.
    #[must_use]
    pub fn placed(&self, fonts: &dyn TextMetrics) -> Vec<ScenePrim> {
        let mut placed = Vec::with_capacity(self.prims.len() + 2 * self.tags.len());
        let mut from = 0;
        for (at, tag) in &self.tags {
            placed.extend_from_slice(&self.prims[from..*at]);
            placed.extend(tag.prims(fonts));
            from = *at;
        }
        placed.extend_from_slice(&self.prims[from..]);
        placed
    }

    /// One shape; `None` for one that cannot be read.
    pub(crate) fn add(&mut self, name: &str, parts: &[Value], place: &Place) -> Option<()> {
        let part = |index: usize| parts.get(index);
        // Kept near the panel: the painter's work grows with a line's length.
        let at = |index: usize| part(index).and_then(near);
        let across = |index: usize| place.x(part(index)?);
        let down = |index: usize| at(index).map(|y| y + place.dy);
        let text = |index: usize| part(index).map(|value| place.words(value));
        let paint = |index: usize| part(index).and_then(ink);
        let thick = |index: usize, or: f32| at(index).map_or(or, |w| w.clamp(0.0, 8.0));
        let area = |kind: AreaKind, label: usize| {
            Some(Area {
                rect: [across(1)?, down(2)?, at(3)?, at(4)?],
                id: text(5)?,
                label: text(label)?,
                kind,
            })
        };
        match name {
            "box" => {
                let [x, y, w, h] = [across(1)?, down(2)?, at(3)?, at(4)?];
                let radius = at(6).map_or(3.0, |r| r.clamp(0.0, 64.0));
                (self.prims).push(ScenePrim::Rect([x, y, x + w, y + h], radius, paint(5)?));
            }
            "circle" => {
                let centre = [across(1)?, down(2)?];
                let radius = at(3)?.clamp(0.0, 256.0);
                let fill = paint(4)?;
                self.prims.push(match paint(5) {
                    Some(ink) => {
                        let width = thick(6, 1.0);
                        ScenePrim::OutlinedCircle(centre, radius, fill, Stroke { width, ink })
                    }
                    None => ScenePrim::Circle(centre, radius, fill),
                });
            }
            "polygon" => {
                let points = part(1)?.as_array()?;
                if points.len() > MAX_POINTS {
                    return None;
                }
                let corner = |point: &Value| {
                    Some([place.x(point.get(0)?)?, near(point.get(1)?)? + place.dy])
                };
                let points: Option<Vec<_>> = points.iter().map(corner).collect();
                let points = points.filter(|points| convex(points))?;
                self.prims.push(ScenePrim::Polygon(points, paint(2)?));
            }
            "line" => {
                let ends = vec![[across(1)?, down(2)?], [across(3)?, down(4)?]];
                let stroke = Stroke {
                    width: thick(7, 1.0),
                    ink: paint(5)?,
                };
                let dash = at(8).map_or(4.0, |d| d.clamp(2.0, 64.0));
                let gap = at(9).map_or(3.0, |g| g.clamp(2.0, 64.0));
                let length = (ends[1][0] - ends[0][0]).hypot(ends[1][1] - ends[0][1]);
                let dashed = part(6).and_then(Value::as_bool) == Some(true)
                    && self.dashed + length <= MAX_DASHED;
                if dashed {
                    self.dashed += length;
                }
                self.prims.push(if dashed {
                    ScenePrim::Dashed(ends, stroke, dash, gap)
                } else {
                    ScenePrim::Line(ends, stroke)
                });
            }
            "text" => {
                let run = TextRun {
                    at: [across(1)?, down(2)? + place.line / 2.0],
                    text: text(4)?,
                    ink: paint(5)?,
                    align: Align::Left,
                    font: FontRole::Body,
                    size: FontRole::Body.reference_size(),
                };
                self.prims.push(ScenePrim::FittedText(run, at(3)?.max(0.0)));
            }
            "plate" => {
                let how = |key: &str| part(6).and_then(|how| how.get(key));
                let is = |key: &str| how(key).and_then(Value::as_bool) == Some(true);
                let align = match (is("right"), is("above")) {
                    (false, false) => Align::Left,
                    (true, false) => Align::Right,
                    (false, true) => Align::BottomLeft,
                    (true, true) => Align::BottomRight,
                };
                let family = if is("mono") {
                    FontFamily::Monospace
                } else {
                    FontFamily::Proportional
                };
                let run = FixedRun {
                    at: [across(1)?, down(2)?],
                    text: text(3)?.chars().take(MAX_TAG_CHARS).collect(),
                    ink: paint(4)?,
                    align,
                    font: FixedFont {
                        family,
                        size: TAG_SIZE,
                        bold: false,
                        italic: false,
                    },
                    wrap: None,
                };
                let edge = how("edge").and_then(ink);
                let tag = Tag {
                    run,
                    fill: paint(5)?,
                    edge: edge.map(|ink| Stroke { width: 1.0, ink }),
                    floor: place.floor,
                };
                self.tags.push((self.prims.len(), tag));
            }
            "press" => self.areas.push(area(AreaKind::Press, 6)?),
            "input" => self.areas.push(area(AreaKind::Input(text(6)?), 7)?),
            "choice" => {
                let options = part(7)?.as_array()?.iter().take(MAX_SHAPES);
                let options = options.map(words).collect();
                (self.areas).push(area(AreaKind::Choice(text(6)?, options), 8)?);
            }
            _ => return None,
        }
        Some(())
    }
}

/// Whether `points` go once around a convex shape.
fn convex(points: &[[f32; 2]]) -> bool {
    let count = points.len();
    let side = |from: usize| {
        let ([ax, ay], [bx, by]) = (points[from % count], points[(from + 1) % count]);
        [bx - ax, by - ay]
    };
    let turns = (0..count).map(|corner| {
        let ([ax, ay], [bx, by]) = (side(corner), side(corner + 1));
        (ax * by - ay * bx).atan2(ax * bx + ay * by)
    });
    let turns: Vec<f32> = turns.collect();
    let one_way = turns.iter().all(|t| *t >= 0.0) || turns.iter().all(|t| *t <= 0.0);
    // A star turns one way too, but more than once around.
    count >= 3 && one_way && turns.iter().sum::<f32>().abs() < 7.0
}

fn number(value: &Value) -> Option<f32> {
    let number = value.as_f64()? as f32;
    number.is_finite().then_some(number)
}

/// A number no farther than the tallest drawing.
fn near(value: &Value) -> Option<f32> {
    number(value).map(|number| number.clamp(-MAX_HEIGHT, MAX_HEIGHT))
}

/// A value as the panel writes it.
fn words(value: &Value) -> String {
    value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned)
}

/// A theme colour by name, `#rrggbb`, or `#rrggbbaa` for one seen through.
fn ink(value: &Value) -> Option<Ink> {
    let token = match value.as_str()? {
        "text" => Token::TextPrimary,
        "dim" => Token::TextMuted,
        "panel" => Token::Control,
        "accent" => Token::Accent,
        "bad" => Token::Warn,
        hex => {
            let digits = hex.strip_prefix('#').filter(|d| d.len() <= 8)?;
            let digits = digits
                .bytes()
                .all(|d| d.is_ascii_hexdigit())
                .then_some(digits)?;
            let value = u32::from_str_radix(digits, 16).ok()?;
            let [r, g, b, a] = match digits.len() {
                6 => (value << 8 | 0xff).to_be_bytes(),
                8 => value.to_be_bytes(),
                _ => return None,
            };
            let over = |channel: u8| ((u16::from(channel) * u16::from(a) + 127) / 255) as u8;
            let premultiplied = [over(r), over(g), over(b), a];
            return Some(Ink::Rgba(PremultipliedRgba::from_premultiplied(
                premultiplied,
            )));
        }
    };
    Some(token.into())
}

/// Whether the panel of `plugin` may reach `script`: one of its own folder, or
/// one of the user's own, which carry no folder.
#[must_use]
pub fn reaches(plugin: &str, script: &str) -> bool {
    match script.split_once('/') {
        None => !script.is_empty(),
        Some((folder, _)) => folder == plugin,
    }
}

/// One entry of a press's `do`, `{call, input}`, as the call to make. `rows`
/// are every watched row and its script.
///
/// # Errors
/// What the panel asked that it may not, said to the user.
pub fn press_call(
    plugin: &str,
    step: &Value,
    rows: &[(String, String)],
) -> Result<Invoke, ModelError> {
    let (call, input) = (step["call"].as_str().unwrap_or_default(), &step["input"]);
    let script_of = |row: &str| {
        let found = rows.iter().find(|(id, _)| id == row);
        found.map(|(_, script)| script.as_str())
    };
    let may = |script: Option<&str>| script.is_some_and(|script| reaches(plugin, script));
    let row = input["row"].as_str();
    let (id, admitted) = if call == WATCH.id {
        // Watching under a row's name gives that row this text.
        let taken = row.and_then(script_of);
        let own = may(input["script"].as_str());
        (WATCH.id, own && (taken.is_none() || may(taken)))
    } else if let Some(spec) = [COUNT, INPUTS, STOP].iter().find(|spec| spec.id == call) {
        (spec.id, may(row.and_then(script_of)))
    } else if call == SCRIPT_EDITOR_CAPABILITY_ID {
        let operation = &input["operation"];
        let opens = matches!(operation["action"].as_str(), Some("open" | "copy"));
        let id = operation["id"].as_str();
        let own = may(id.map(|id| id.strip_prefix(STRATEGY).unwrap_or(id)));
        (SCRIPT_EDITOR_CAPABILITY_ID, opens && own)
    } else if call == MARK_SET_CAPABILITY_ID {
        // How the marks draw: a display choice, on no script.
        (MARK_SET_CAPABILITY_ID, true)
    } else if call == SWITCH_CAPABILITY_ID && plugin == MANAGER {
        (SWITCH_CAPABILITY_ID, true)
    } else if call == FORM_CAPABILITY_ID && plugin == MANAGER {
        (FORM_CAPABILITY_ID, true)
    } else {
        let refused = format!("a panel cannot call '{call}'");
        return Err(ModelError::invalid(refused));
    };
    if !admitted {
        return Err(ModelError::invalid(format!(
            "{call}: a panel reaches only its plugin's scripts and your own"
        )));
    }
    Ok(Invoke::new(CommandId::new(id), input))
}

#[cfg(test)]
#[path = "plugin_panel_tests.rs"]
mod tests;
