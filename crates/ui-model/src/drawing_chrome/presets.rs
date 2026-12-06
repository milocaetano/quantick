use std::ops::DerefMut;

use quantick_appearance::Ground;
use quantick_drawings::{DrawingStyle, DrawingTool, PresetContext, PresetHost};

use super::bar_state::BarState;
use super::{Drawing, DrawingChromeAsk, SavedDefault};

/// One write to the preset bank, recorded rather than performed.
///
/// The bank is host state that persists to disk on every write, so the
/// surface cannot hold a `&mut` to it any more than it can hold one to a
/// pane. [`RecordingPresetHost`] reads through the borrowed bank and pushes
/// these; the host replays them.
#[derive(Debug, Clone, PartialEq)]
pub enum PresetWrite {
    Save {
        tool_id: String,
        name: String,
        value: toml::Value,
    },
    Delete {
        tool_id: String,
        name: String,
    },
    SetDefaultPreset {
        tool_id: String,
        name: Option<String>,
    },
    SetDefaultStyle {
        tool_id: String,
        ground: Ground,
        style: Option<DrawingStyle>,
    },
    SetDefaultConfig {
        tool_id: String,
        ground: Ground,
        value: Option<toml::Value>,
    },
}

impl PresetWrite {
    /// Replay this write onto the real bank.
    ///
    /// One `match` over an enum the host cannot extend by accident: a variant
    /// added to [`PresetWrite`] without a line here does not compile, which is
    /// the property that makes recording the writes safe at all.
    pub fn apply_to(self, bank: &mut dyn PresetHost) {
        match self {
            Self::Save {
                tool_id,
                name,
                value,
            } => {
                // Overwrite: the recorder already answered the "is that name
                // taken" question against this same bank, and answering it
                // twice would refuse a save the trader was told had succeeded.
                bank.save_custom_preset(&tool_id, &name, value, true);
            }
            Self::Delete { tool_id, name } => bank.delete_custom_preset(&tool_id, &name),
            Self::SetDefaultPreset { tool_id, name } => bank.set_default_preset(&tool_id, name),
            Self::SetDefaultStyle {
                tool_id,
                ground,
                style,
            } => bank.set_default_style(&tool_id, ground, style),
            Self::SetDefaultConfig {
                tool_id,
                ground,
                value,
            } => bank.set_default_config(&tool_id, ground, value),
        }
    }
}

/// A [`PresetHost`] that reads the real bank and writes into a list.
///
/// The tool-owned inspector tab talks to the bank through `PresetHost`, which
/// is already a port — but its five mutating methods persist to disk, so the
/// surface records them and the host replays them on the same frame. Every
/// read is delegated, unchanged, to the bank the env borrowed.
///
/// [`PresetHost::save_custom_preset`] is the one method whose answer the
/// caller reads immediately: `false` means "that name is taken and you did
/// not say overwrite". It is answered here from the bank's own
/// [`PresetHost::load_custom_preset`] rather than from a copy of the store's
/// rule, and `recorder_refuses_a_taken_name_exactly_as_the_bank_does` pins
/// the two together.
///
/// **A read sees the writes this frame already made.** The bank is not
/// mutated until the host replays the list, so consulting it alone would let
/// one frame delete a preset and then be told the name it just freed is still
/// taken — and would list a preset the trader deleted a moment ago. Every
/// name-answering read therefore checks the pending writes first, newest
/// wins, exactly as replaying them onto the bank would.
pub struct RecordingPresetHost<'a> {
    bank: &'a dyn PresetHost,
    writes: Vec<PresetWrite>,
}

impl<'a> RecordingPresetHost<'a> {
    pub fn new(bank: &'a dyn PresetHost) -> Self {
        Self {
            bank,
            // Not `with_capacity`: the overwhelmingly common frame records
            // nothing, and an empty `Vec` does not allocate.
            writes: Vec::new(),
        }
    }
}

impl RecordingPresetHost<'_> {
    /// The writes this frame recorded, in the order they were made.
    pub fn into_writes(self) -> Vec<PresetWrite> {
        self.writes
    }
}

impl RecordingPresetHost<'_> {
    /// Whether a preset by that name would exist once this frame's writes are
    /// replayed. The newest pending write about the name wins; with none, the
    /// bank answers.
    fn pending_exists(&self, tool_id: &str, name: &str) -> Option<bool> {
        self.writes.iter().rev().find_map(|write| match write {
            PresetWrite::Save {
                tool_id: t,
                name: n,
                ..
            } if t == tool_id && n == name => Some(true),
            PresetWrite::Delete {
                tool_id: t,
                name: n,
            } if t == tool_id && n == name => Some(false),
            _ => None,
        })
    }

    fn exists(&self, tool_id: &str, name: &str) -> bool {
        self.pending_exists(tool_id, name)
            .unwrap_or_else(|| self.bank.load_custom_preset(tool_id, name).is_some())
    }
}

impl PresetHost for RecordingPresetHost<'_> {
    fn theme(&self) -> Option<&quantick_appearance::ResolvedTheme> {
        self.bank.theme()
    }
    fn theme_revision(&self) -> u64 {
        self.bank.theme_revision()
    }
    fn custom_preset_names(&self, tool_id: &str) -> Vec<String> {
        let mut names = self.bank.custom_preset_names(tool_id);
        for write in &self.writes {
            match write {
                PresetWrite::Save {
                    tool_id: t, name, ..
                } if t == tool_id => {
                    if !names.contains(name) {
                        names.push(name.clone());
                    }
                }
                PresetWrite::Delete { tool_id: t, name } if t == tool_id => {
                    names.retain(|held| held != name);
                }
                _ => {}
            }
        }
        // The bank hands these back in `BTreeMap` order; a name appended here
        // has to land in the same place, or the combo box reorders itself for
        // one frame after a save.
        names.sort();
        names
    }

    fn load_custom_preset(&self, tool_id: &str, name: &str) -> Option<toml::Value> {
        match self.pending_exists(tool_id, name) {
            Some(false) => None,
            Some(true) => self.writes.iter().rev().find_map(|write| match write {
                PresetWrite::Save {
                    tool_id: t,
                    name: n,
                    value,
                } if t == tool_id && n == name => Some(value.clone()),
                _ => None,
            }),
            None => self.bank.load_custom_preset(tool_id, name),
        }
    }

    fn save_custom_preset(
        &mut self,
        tool_id: &str,
        name: &str,
        value: toml::Value,
        overwrite: bool,
    ) -> bool {
        if !overwrite && self.exists(tool_id, name) {
            return false;
        }
        self.writes.push(PresetWrite::Save {
            tool_id: tool_id.to_owned(),
            name: name.to_owned(),
            value,
        });
        true
    }

    fn delete_custom_preset(&mut self, tool_id: &str, name: &str) {
        self.writes.push(PresetWrite::Delete {
            tool_id: tool_id.to_owned(),
            name: name.to_owned(),
        });
    }

    fn default_preset(&self, tool_id: &str) -> Option<String> {
        self.bank.default_preset(tool_id)
    }

    fn set_default_preset(&mut self, tool_id: &str, name: Option<String>) {
        self.writes.push(PresetWrite::SetDefaultPreset {
            tool_id: tool_id.to_owned(),
            name,
        });
    }

    fn default_style(&self, tool_id: &str, ground: Ground) -> Option<DrawingStyle> {
        self.bank.default_style(tool_id, ground)
    }

    fn set_default_style(&mut self, tool_id: &str, ground: Ground, style: Option<DrawingStyle>) {
        self.writes.push(PresetWrite::SetDefaultStyle {
            tool_id: tool_id.to_owned(),
            ground,
            style,
        });
    }

    fn default_config(&self, tool_id: &str, ground: Ground) -> Option<toml::Value> {
        self.bank.default_config(tool_id, ground)
    }

    fn set_default_config(&mut self, tool_id: &str, ground: Ground, value: Option<toml::Value>) {
        self.writes.push(PresetWrite::SetDefaultConfig {
            tool_id: tool_id.to_owned(),
            ground,
            value,
        });
    }

    fn has_default_config(&self, tool_id: &str, ground: Ground) -> bool {
        self.bank.has_default_config(tool_id, ground)
    }
}

/// Which tab paints the "defaults for new drawings" row. Both tabs offer the
/// same writes; each keeps the look and words it has always had.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    /// The inspector's Style tab: a caption above full-size buttons, the
    /// colour-on-every-tool button, and a notice for every press.
    Style,
    /// The Fib Levels tab: small buttons behind an inline caption, no
    /// every-tool button and no notice.
    FibLevels,
}

/// The defaults row for new drawings, decided once for both tabs.
///
/// New objects only: a default that repainted the marks already on the chart
/// would be a bulk edit nobody asked for.
#[derive(Debug, Clone, PartialEq)]
pub struct DefaultsRow {
    /// The small caption naming the row.
    pub caption: &'static str,
    /// The caption sits in front of the buttons on one unwrapped line (Fib
    /// Levels) rather than above a wrapping row (Style).
    pub inline_caption: bool,
    pub buttons: Vec<DefaultButton>,
}

/// One button of a [`DefaultsRow`].
#[derive(Debug, Clone, PartialEq)]
pub struct DefaultButton {
    pub label: &'static str,
    pub hint: String,
    /// Painted as a small button.
    pub small: bool,
    /// The write a press makes; also the notice it raises when the row has one.
    pub saved: SavedDefault,
    notice: bool,
}

impl DefaultButton {
    /// Perform the press on `presets`' ground. Answers the notice to show, if
    /// this row raises one.
    pub fn apply<H>(
        &self,
        drawing: &Drawing,
        presets: &mut PresetContext<H>,
    ) -> Option<SavedDefault>
    where
        H: DerefMut,
        H::Target: PresetHost,
    {
        match self.saved {
            SavedDefault::OneTool(_) => presets.save_tool_default(drawing),
            SavedDefault::EveryTool(_) => presets.save_style_on_every_tool(drawing.style),
            SavedDefault::Forgotten(_) => presets.reset_tool_default(drawing.tool),
        }
        self.notice.then_some(self.saved)
    }
}

/// Record the armed pencil's bar restyling the preset of `tool` to `after`
/// into `ask`, so its next stroke opens with it: held on `bar` until the
/// gesture has `settled`, then asked once
/// ([`BarState::settle_pencil_style`]). A look left alone asks nothing.
pub fn ask_pencil_style(
    ask: &mut DrawingChromeAsk,
    bar: &mut BarState,
    presets: PresetContext<&dyn PresetHost>,
    tool: DrawingTool,
    after: DrawingStyle,
    settled: bool,
) {
    let before = presets.new_drawing(tool).style;
    if let Some(after) = bar.settle_pencil_style(tool, before, after, settled) {
        remember_pencil_style(ask, presets, tool, before, after);
    }
}

/// Ask the write an edit owes when the pencil's bar closed, or the pencil
/// went down, before its gesture settled ([`BarState::step_frame`]), so the
/// next stroke still opens with it. Dropped when the preset it was made over
/// changed underneath. Called every frame after the step; asks at most once.
pub fn ask_pencil_flush(
    ask: &mut DrawingChromeAsk,
    bar: &mut BarState,
    presets: PresetContext<&dyn PresetHost>,
) {
    let Some(edit) = bar.take_closed_pencil_edit() else {
        return;
    };
    if presets.new_drawing(edit.tool).style == edit.over {
        remember_pencil_style(ask, presets, edit.tool, edit.over, edit.look);
    }
}

/// Record the preset of `tool` going from `before` to `after` into `ask`.
fn remember_pencil_style(
    ask: &mut DrawingChromeAsk,
    presets: PresetContext<&dyn PresetHost>,
    tool: DrawingTool,
    before: DrawingStyle,
    after: DrawingStyle,
) {
    let mut recorder = RecordingPresetHost::new(presets.host());
    if presets
        .on(&mut recorder)
        .remember_style(tool, before, after)
    {
        ask.presets.extend(recorder.into_writes());
    }
}

/// The defaults row `kind` shows for `tool` on a pane of `ground`;
/// `has_saved` offers "Reset to factory", which otherwise has nothing to
/// forget.
pub fn defaults_row(
    tool: DrawingTool,
    ground: Ground,
    has_saved: bool,
    kind: RowKind,
) -> DefaultsRow {
    let name = tool.name().to_lowercase();
    let style = kind == RowKind::Style;
    let button = |label, saved: SavedDefault, fib_hint: &str| DefaultButton {
        label,
        hint: if style {
            saved.hint(&name)
        } else {
            fib_hint.to_owned()
        },
        small: !style,
        saved,
        notice: style,
    };
    let mut buttons = vec![button(
        "Save as default",
        SavedDefault::OneTool(ground),
        "New objects of this tool open with these levels, colours and labels",
    )];
    // Style only, and that is not a shortcut: a Fib's level list means
    // nothing to a rectangle, so the one property every tool shares is the
    // only one this can carry.
    if style {
        buttons.push(button(
            "Colour on all tools",
            SavedDefault::EveryTool(ground),
            "",
        ));
    }
    if has_saved {
        buttons.push(button(
            "Reset to factory",
            SavedDefault::Forgotten(ground),
            concat!(
                "New objects on charts of this ground go back to the built-in ",
                "levels and colours; saved presets and the default preset are kept"
            ),
        ));
    }
    DefaultsRow {
        // The Fib caption is named because "Set as default" sits four rows up
        // and means the neighbouring thing: that one promotes a preset the
        // trader *named*, this one takes the setup in front of them as it
        // stands. Without the words in front, two buttons a thumb apart read
        // as the same button.
        caption: if style {
            "Default for new drawings"
        } else {
            "New objects"
        },
        inline_caption: !style,
        buttons,
    }
}
