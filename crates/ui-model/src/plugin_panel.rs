//! A plugin's drawer panel, read from what its script answered: the drawing as
//! scene prims and press areas, and which named calls a press may make.
//!
//! Contract: the script decides everything drawn, in points from the panel's
//! top left. A press answers `{memo, do}`; `do` reaches only the calls
//! [`press_call`] admits, over the plugin's own scripts and the user's own.

use quantick_appearance::scene::{Ink, ScenePrim, Stroke, TextRun};
use quantick_appearance::{FontRole, PremultipliedRgba, Token, scene::Align};
use quantick_control_handlers::plugin_list::SWITCH_CAPABILITY_ID;
use quantick_control_wire::command::{CommandId, Invoke};
use quantick_control_wire::lock_script::{COUNT, INPUTS, STOP, WATCH};
use quantick_control_wire::script_editor::SCRIPT_EDITOR_CAPABILITY_ID;
use quantick_stores::script_library::STRATEGY;
use serde_json::{Value, json};

use crate::error::ModelError;

/// The most shapes of one drawing, and options of one list, that are read.
const MAX_SHAPES: usize = 2_000;
/// The tallest drawing, in points, and how far from its corner a shape reaches.
const MAX_HEIGHT: f32 = 20_000.0;
/// The most length of dashed line in one drawing: the painter makes a shape of
/// every few points of it. Past it a line is drawn whole.
const MAX_DASHED: f32 = 100_000.0;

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
    /// The dashed length so far.
    dashed: f32,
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
    let shapes = answer["shapes"].as_array().into_iter().flatten();
    for shape in shapes.take(MAX_SHAPES) {
        let parts = shape.as_array().map(Vec::as_slice).unwrap_or_default();
        let name = parts.first().and_then(Value::as_str).unwrap_or("?");
        if drawing.add(name, parts, line).is_none() && !drawing.unknown.iter().any(|n| n == name) {
            drawing.unknown.push(name.to_owned());
        }
    }
    drawing
}

impl Drawing {
    /// One shape; `None` for one that cannot be read.
    fn add(&mut self, name: &str, parts: &[Value], line: f32) -> Option<()> {
        // Kept near the panel: the painter's work grows with a line's length.
        let at = |index: usize| {
            let number = parts.get(index).and_then(number)?;
            Some(number.clamp(-MAX_HEIGHT, MAX_HEIGHT))
        };
        let text = |index: usize| parts.get(index).map(words);
        let area = |kind: AreaKind, label: usize| {
            Some(Area {
                rect: [at(1)?, at(2)?, at(3)?, at(4)?],
                id: text(5)?,
                label: text(label)?,
                kind,
            })
        };
        match name {
            "box" => {
                let [x, y, w, h] = [at(1)?, at(2)?, at(3)?, at(4)?];
                let fill = ink(parts.get(5)?)?;
                (self.prims).push(ScenePrim::Rect([x, y, x + w, y + h], 3.0, fill));
            }
            "line" => {
                let ends = vec![[at(1)?, at(2)?], [at(3)?, at(4)?]];
                let stroke = Stroke {
                    width: 1.0,
                    ink: ink(parts.get(5)?)?,
                };
                let length = (ends[1][0] - ends[0][0]).hypot(ends[1][1] - ends[0][1]);
                let dashed = parts.get(6).and_then(Value::as_bool) == Some(true)
                    && self.dashed + length <= MAX_DASHED;
                if dashed {
                    self.dashed += length;
                }
                self.prims.push(if dashed {
                    ScenePrim::Dashed(ends, stroke, 4.0, 3.0)
                } else {
                    ScenePrim::Line(ends, stroke)
                });
            }
            "text" => {
                let run = TextRun {
                    at: [at(1)?, at(2)? + line / 2.0],
                    text: text(4)?,
                    ink: ink(parts.get(5)?)?,
                    align: Align::Left,
                    font: FontRole::Body,
                    size: FontRole::Body.reference_size(),
                };
                self.prims.push(ScenePrim::FittedText(run, at(3)?.max(0.0)));
            }
            "press" => self.areas.push(area(AreaKind::Press, 6)?),
            "input" => self.areas.push(area(AreaKind::Input(text(6)?), 7)?),
            "choice" => {
                let options = parts.get(7)?.as_array()?.iter().take(MAX_SHAPES);
                let options = options.map(words).collect();
                (self.areas).push(area(AreaKind::Choice(text(6)?, options), 8)?);
            }
            _ => return None,
        }
        Some(())
    }
}

fn number(value: &Value) -> Option<f32> {
    let number = value.as_f64()? as f32;
    number.is_finite().then_some(number)
}

/// A value as the panel writes it.
fn words(value: &Value) -> String {
    value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned)
}

/// A theme colour by name, or `#rrggbb`.
fn ink(value: &Value) -> Option<Ink> {
    let token = match value.as_str()? {
        "text" => Token::TextPrimary,
        "dim" => Token::TextMuted,
        "panel" => Token::Control,
        "accent" => Token::Accent,
        "bad" => Token::Warn,
        hex => {
            let digits = hex.strip_prefix('#').filter(|d| d.len() == 6)?;
            let [_, r, g, b] = u32::from_str_radix(digits, 16).ok()?.to_be_bytes();
            return Some(Ink::Rgba(PremultipliedRgba::from_rgb(r, g, b)));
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
    } else if call == SWITCH_CAPABILITY_ID && plugin == MANAGER {
        (SWITCH_CAPABILITY_ID, true)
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
