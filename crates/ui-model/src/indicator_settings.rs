//! One addressed indicator editor. The host retains descriptor, preset and worker authority.
use crate::indicator_layout::IndicatorEdit;
use quantick_chart::indicator_registry::{TabSlot, remap_side};
use quantick_chart::indicator_session::{IndicatorCommand, SlotId};
use quantick_chart::indicator_views::IndicatorView;
use quantick_chart_interaction::pane::PaneSide;
use quantick_indicators::{InputSpec, InputValue, bind_by_position, carry_by_name};

#[path = "indicator_settings/preset.rs"]
mod preset;
pub use preset::PresetEditor;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsTab {
    #[default]
    Inputs,
    Style,
}

impl SettingsTab {
    /// `QUANTICK_INDICATOR_SETTINGS`: `<index>` or `<index>:<tab>`, the tab
    /// `inputs`/`0` or `style`/`1`. Nonsense is no hook rather than a guessed
    /// one: a capture of the wrong tab would claim to show what it does not.
    #[must_use]
    pub fn hook(value: &str) -> Option<(usize, Self)> {
        let (index, tab) = value.split_once(':').unwrap_or((value, "inputs"));
        let index = index.trim().parse::<usize>().ok()?;
        let tab = match tab.trim().to_ascii_lowercase().as_str() {
            "inputs" | "0" => Self::Inputs,
            "style" | "1" => Self::Style,
            _ => return None,
        };
        Some((index, tab))
    }
}

#[derive(Debug)]
pub struct SettingsDialog {
    pub target: TabSlot,
    pub title: String,
    pub tab: SettingsTab,
    pub draft: Vec<InputValue>,
    pub committed: Vec<InputValue>,
    /// The inputs `draft` and `committed` hold a value for, one each.
    pub declared: Vec<InputSpec>,
    /// What the target's chart ran when last read, a preview included.
    pub running: Vec<InputValue>,
    pub previewed: bool,
    pub settled: bool,
    pub preset_label: Option<String>,
    pub preset_name_draft: String,
}

impl SettingsDialog {
    /// Whether `view` still runs what it did when last read.
    fn follows(&self, view: &IndicatorView) -> bool {
        self.declared == view.descriptor.inputs && self.running == view.input_values
    }
}

#[derive(Debug, Default)]
pub struct State {
    dialog: Option<SettingsDialog>,
}

impl State {
    pub fn dialog(&self) -> Option<&SettingsDialog> {
        self.dialog.as_ref()
    }

    pub fn target(&self) -> Option<TabSlot> {
        self.dialog().map(|dialog| dialog.target)
    }

    pub fn previewed(&self) -> bool {
        self.dialog().is_some_and(|dialog| dialog.previewed)
    }

    /// The draft and the applied value of input `index`; `None` for one the
    /// dialog holds no value for.
    pub fn values_at(&self, index: usize) -> Option<(&InputValue, &InputValue)> {
        let dialog = self.dialog()?;
        dialog.draft.get(index).zip(dialog.committed.get(index))
    }

    /// What a frame tells the dialog of the `view` the host resolved at `at`:
    /// whether its target still stands, and what its chart runs when that
    /// changed. `by_name` is how that chart's reload binds its inputs.
    #[must_use]
    pub fn observe(
        &self,
        at: Option<TabSlot>,
        view: Option<&IndicatorView>,
        by_name: bool,
    ) -> [Option<Intent>; 2] {
        let target = Intent::ObserveTarget {
            valid: at == self.target() && view.is_some(),
            label: view.map_or_else(String::new, |view| view.label().to_owned()),
            has_style: view.is_some_and(|view| !view.descriptor.plots.is_empty()),
        };
        let changed = (self.dialog().zip(view)).filter(|(dialog, view)| !dialog.follows(view));
        let running = changed.map(|(_, view)| Intent::Running {
            declared: view.descriptor.inputs.clone(),
            values: view.input_values.clone(),
            by_name,
        });
        [Some(target), running]
    }

    /// The slot whose unapplied draft the pane `side` of tab `tab` is showing,
    /// which its legend marks; `None` when nothing is previewed there.
    pub fn previewed_slot(&self, tab: u64, side: PaneSide) -> Option<SlotId> {
        self.dialog()
            .filter(|dialog| dialog.previewed && dialog.target.tab == tab && dialog.target.side == side)
            .map(|dialog| dialog.target.slot)
    }
}

pub const DEFAULT_PRESET: &str = "Default";
pub const DISPLAY_SECTION: &str = "Display";

#[derive(Debug, Default, PartialEq, Eq)]
pub enum SettingsOutcome {
    #[default]
    Open,
    Close,
    Apply,
    Preview,
    LoadPreset(Option<String>),
    SavePreset(String),
    DeletePreset(String),
    StyleChanged,
}

#[derive(Debug)]
pub enum Intent {
    /// The host has resolved this address to a real view and its values.
    Open {
        target: TabSlot,
        title: String,
        declared: Vec<InputSpec>,
        values: Vec<InputValue>,
    },
    /// The target's chart now runs `values` under the inputs `declared`.
    /// `by_name` is how the chart bound them to a new declaration, else by
    /// position.
    Running {
        declared: Vec<InputSpec>,
        values: Vec<InputValue>,
        by_name: bool,
    },
    ObserveTarget {
        valid: bool,
        label: String,
        has_style: bool,
    },
    SelectTab(SettingsTab),
    EditInput {
        index: usize,
        value: InputValue,
    },
    EditPresetName(String),
    /// Native facts, after preset-row and button precedence has been observed.
    FinishPaint {
        changed: bool,
        style_changed: bool,
        outcome: SettingsOutcome,
        window_closed: bool,
        escape: bool,
    },
    Apply,
    Preview,
    Close,
    PresetLoaded {
        target: TabSlot,
        values: Vec<InputValue>,
        label: String,
    },
    PresetSaved {
        target: TabSlot,
        name: String,
    },
    PresetDeleted {
        target: TabSlot,
        name: String,
    },
    ContextPaneMoved {
        tab: u64,
        from: usize,
        to: usize,
    },
}

impl Intent {
    /// Open the dialog on `target` with `view`'s label and bound values.
    #[must_use]
    pub fn open_on(target: TabSlot, view: &IndicatorView) -> Self {
        Self::Open {
            target,
            title: view.label().to_owned(),
            declared: view.descriptor.inputs.clone(),
            values: view.input_values.clone(),
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum Change {
    Inputs {
        target: TabSlot,
        values: Vec<InputValue>,
        commit: bool,
    },
    Style(TabSlot),
}

impl Change {
    /// The slot the change edits.
    #[must_use]
    pub fn target(&self) -> TabSlot {
        match self {
            Self::Inputs { target, .. } | Self::Style(target) => *target,
        }
    }

    /// Split the change into the persisted edit and the worker command: only
    /// a committed input change persists, a preview stays with the worker.
    /// `declared` is what the slot's view declares, which the values are under.
    #[must_use]
    pub fn route(self, declared: &[InputSpec]) -> (Option<IndicatorEdit>, Option<IndicatorCommand>) {
        match self {
            Self::Style(target) => (Some(IndicatorEdit::Style(target)), None),
            Self::Inputs {
                target,
                values,
                commit,
            } => (
                commit.then(|| IndicatorEdit::Inputs(target, values.clone())),
                Some(IndicatorCommand::SetInputs {
                    slot: target.slot,
                    values,
                    declared: declared.to_vec(),
                }),
            ),
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum LocalOperation {
    Load {
        target: TabSlot,
        name: Option<String>,
    },
    Save {
        target: TabSlot,
        name: String,
        values: Vec<InputValue>,
    },
    Delete {
        target: TabSlot,
        name: String,
    },
}

#[derive(Debug, Default, PartialEq)]
pub struct Effects {
    pub local_operation: Option<LocalOperation>,
    pub changes: Vec<Change>,
}

pub struct Model;
impl crate::Model for Model {
    type State = State;
    type Intent = Intent;
    type Effects = Effects;

    fn update(state: &mut State, intent: Intent) -> Effects {
        match intent {
            Intent::Open {
                target,
                title,
                declared,
                values,
            } => {
                state.dialog = Some(SettingsDialog {
                    target,
                    title,
                    tab: SettingsTab::Inputs,
                    committed: values.clone(),
                    running: values.clone(),
                    draft: values,
                    declared,
                    previewed: false,
                    settled: false,
                    preset_label: None,
                    preset_name_draft: String::new(),
                });
            }
            Intent::Running {
                declared,
                values,
                by_name,
            } => {
                let Some(dialog) = &mut state.dialog else {
                    return Effects::default();
                };
                let redeclared = dialog.declared != declared;
                if redeclared {
                    let shown = !dialog.previewed && dialog.committed == dialog.running;
                    let current: Vec<_> = values.iter().cloned().map(Some).collect();
                    for held in [&mut dialog.draft, &mut dialog.committed] {
                        *held = if shown {
                            values.clone()
                        } else if by_name {
                            carry_by_name(&dialog.declared, held, &declared, &current)
                        } else {
                            let cells: Vec<_> = held.drain(..).map(Some).collect();
                            bind_by_position(&declared, &cells).values
                        };
                    }
                    dialog.declared = declared;
                }
                // A reloaded chart runs the applied values: preview the draft
                // again.
                let reverted = values == dialog.committed && values != dialog.draft;
                dialog.running = values;
                if dialog.previewed && (redeclared || reverted) {
                    return finish(state, SettingsOutcome::Preview);
                }
            }
            Intent::ObserveTarget {
                valid,
                label,
                has_style,
            } => {
                if !valid {
                    state.dialog = None;
                } else if let Some(dialog) = &mut state.dialog {
                    dialog.title = label;
                    if !has_style {
                        dialog.tab = SettingsTab::Inputs;
                    }
                }
            }
            Intent::SelectTab(tab) => {
                if let Some(dialog) = &mut state.dialog {
                    dialog.tab = tab;
                }
            }
            Intent::EditInput { index, value } => {
                if let Some(dialog) = &mut state.dialog
                    && let Some(cell) = dialog.draft.get_mut(index)
                {
                    *cell = value;
                }
            }
            Intent::EditPresetName(name) => {
                if let Some(dialog) = &mut state.dialog {
                    dialog.preset_name_draft = name;
                }
            }
            Intent::FinishPaint {
                mut changed,
                style_changed,
                mut outcome,
                window_closed,
                escape,
            } => {
                let Some(dialog) = &mut state.dialog else {
                    return Effects::default();
                };
                if !dialog.settled {
                    dialog.settled = true;
                    if changed {
                        dialog.committed = dialog.draft.clone();
                        changed = false;
                    }
                }
                if changed && outcome == SettingsOutcome::Open {
                    dialog.preset_label = None;
                    outcome = SettingsOutcome::Preview;
                }
                if style_changed && outcome == SettingsOutcome::Open {
                    outcome = SettingsOutcome::StyleChanged;
                }
                if window_closed || escape {
                    outcome = SettingsOutcome::Close;
                }
                return finish(state, outcome);
            }
            Intent::Apply => return finish(state, SettingsOutcome::Apply),
            Intent::Preview => return finish(state, SettingsOutcome::Preview),
            Intent::Close => return finish(state, SettingsOutcome::Close),
            Intent::PresetLoaded {
                target,
                values,
                label,
            } => {
                if let Some(dialog) = &mut state.dialog
                    && dialog.target == target
                {
                    dialog.draft = values;
                    dialog.preset_label = Some(label);
                    return finish(state, SettingsOutcome::Preview);
                }
            }
            Intent::PresetSaved { target, name } => {
                if let Some(dialog) = &mut state.dialog
                    && dialog.target == target
                {
                    dialog.preset_label = Some(name.trim().to_owned());
                    dialog.preset_name_draft.clear();
                }
            }
            Intent::PresetDeleted { target, name } => {
                if let Some(dialog) = &mut state.dialog
                    && dialog.target == target
                    && dialog.preset_label.as_deref() == Some(&name)
                {
                    dialog.preset_label = None;
                }
            }
            Intent::ContextPaneMoved { tab, from, to } => {
                if let Some(dialog) = &mut state.dialog
                    && dialog.target.tab == tab
                {
                    dialog.target.side = remap_side(dialog.target.side, from, to);
                }
            }
        }
        Effects::default()
    }
}

fn finish(state: &mut State, outcome: SettingsOutcome) -> Effects {
    let Some(dialog) = &mut state.dialog else {
        return Effects::default();
    };
    let target = dialog.target;
    let mut effects = Effects::default();
    match outcome {
        SettingsOutcome::Open => {}
        SettingsOutcome::Close => {
            if dialog.previewed {
                effects.changes.push(Change::Inputs {
                    target,
                    values: dialog.committed.clone(),
                    commit: false,
                });
            }
            state.dialog = None;
        }
        SettingsOutcome::Apply | SettingsOutcome::Preview => {
            let commit = outcome == SettingsOutcome::Apply;
            if commit {
                dialog.committed = dialog.draft.clone();
            }
            dialog.previewed = !commit;
            effects.changes.push(Change::Inputs {
                target,
                values: dialog.draft.clone(),
                commit,
            });
        }
        SettingsOutcome::StyleChanged => effects.changes.push(Change::Style(target)),
        SettingsOutcome::LoadPreset(name) => {
            effects.local_operation = Some(LocalOperation::Load { target, name });
        }
        SettingsOutcome::SavePreset(name) => {
            effects.local_operation = Some(LocalOperation::Save {
                target,
                name,
                values: dialog.draft.clone(),
            });
        }
        SettingsOutcome::DeletePreset(name) => {
            effects.local_operation = Some(LocalOperation::Delete { target, name });
        }
    }
    effects
}

/// The dialog's closing button and its hover. While a preview is pending the
/// same button destroys work, and its name must say so (trader-ux review).
#[must_use]
pub fn close_words(previewed: bool) -> (&'static str, &'static str) {
    if previewed {
        (
            "Discard",
            "close and revert the chart to the applied values",
        )
    } else {
        ("Close", "close without applying the current edits")
    }
}

pub fn split_section(title: &str) -> (&str, &str) {
    title
        .split_once(": ")
        .map_or(("", title), |(section, label)| (section, label))
}

/// Presentation ordering never changes positional binding of values.
pub fn row_order(specs: &[InputSpec]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..specs.len()).collect();
    order.sort_by_key(|&index| split_section(specs[index].title()).0 != DISPLAY_SECTION);
    order
}

/// Drag sensitivity of a float input that declares no `step`.
pub const DEFAULT_FLOAT_DRAG_SPEED: f64 = 0.1;

/// `(min, max, step, options)` as a numeric spec declares them.
pub type NumericParts<'a, T> = (Option<T>, Option<T>, Option<T>, &'a [T]);

/// The two numeric spec variants, so one decision covers both.
pub trait NumericInput: Copy + PartialEq + std::fmt::Display + Sized {
    const LOWEST: Self;
    const HIGHEST: Self;
    /// Drag speed when the spec declares no step; `None` keeps the widget's own.
    const DEFAULT_SPEED: Option<f64>;
    /// The declared parts when `spec` is this variant.
    fn parts(spec: &InputSpec) -> Option<NumericParts<'_, Self>>;
    fn as_f64(self) -> f64;
    /// What a slider keeps of a value it moved from `before` on the grid
    /// `lo + k * step`; one it did not move stays exactly as it was.
    fn kept_on_step(self, _before: Self, _lo: Self, _step: Option<f64>) -> Self {
        self
    }
}

impl NumericInput for i64 {
    const LOWEST: Self = i64::MIN;
    const HIGHEST: Self = i64::MAX;
    const DEFAULT_SPEED: Option<f64> = None;
    fn parts(spec: &InputSpec) -> Option<NumericParts<'_, Self>> {
        match spec {
            InputSpec::Int {
                min,
                max,
                step,
                options,
                ..
            } => Some((*min, *max, *step, options)),
            _ => None,
        }
    }
    fn as_f64(self) -> f64 {
        self as f64
    }
}

impl NumericInput for f64 {
    const LOWEST: Self = f64::MIN;
    const HIGHEST: Self = f64::MAX;
    const DEFAULT_SPEED: Option<f64> = Some(DEFAULT_FLOAT_DRAG_SPEED);
    fn parts(spec: &InputSpec) -> Option<NumericParts<'_, Self>> {
        match spec {
            InputSpec::Float {
                min,
                max,
                step,
                options,
                ..
            } => Some((*min, *max, *step, options)),
            _ => None,
        }
    }
    fn as_f64(self) -> f64 {
        self
    }
    fn kept_on_step(self, before: f64, lo: f64, step: Option<f64>) -> f64 {
        match step {
            Some(step) if self != before => crate::number_field::on_decimal_step(self, lo, step),
            _ => self,
        }
    }
}

/// The control a numeric input is drawn as; the painter only builds it.
#[derive(Debug, Clone, PartialEq)]
pub enum NumericControl<'a, T> {
    /// A declared option list is a *closed* set: a choice of exactly these,
    /// the only control that cannot produce a value the indicator refuses.
    Options(&'a [T]),
    /// Both bounds declared: the author says this axis is worth sweeping.
    Slider { lo: T, hi: T, step: Option<f64> },
    /// No closed range: a typeable field clamped on its declared side only,
    /// its hint naming that bound before a typed value silently clamps.
    Field {
        range: Option<std::ops::RangeInclusive<T>>,
        speed: Option<f64>,
        hint: Option<String>,
    },
}

impl<'a, T: NumericInput> NumericControl<'a, T> {
    /// `None` when `spec` is not the `T` variant.
    pub fn of(spec: &'a InputSpec) -> Option<Self> {
        let (min, max, step, options) = T::parts(spec)?;
        let step = step.map(T::as_f64);
        Some(match (min, max) {
            _ if !options.is_empty() => Self::Options(options),
            (Some(lo), Some(hi)) => Self::Slider { lo, hi, step },
            _ => Self::Field {
                range: min
                    .map(|lo| lo..=T::HIGHEST)
                    .or(max.map(|hi| T::LOWEST..=hi)),
                speed: step.or(T::DEFAULT_SPEED),
                hint: range_hint(min, max),
            },
        })
    }
}

/// The half-open bound a numeric spec declares, spelled for a tooltip. `None`
/// when it declares neither: an empty parenthesis is chrome saying nothing.
pub fn range_hint<T: NumericInput>(min: Option<T>, max: Option<T>) -> Option<String> {
    match (min, max) {
        (Some(lo), Some(hi)) => Some(format!("{lo} to {hi}")),
        (Some(lo), None) => Some(format!("{lo} or more")),
        (None, Some(hi)) => Some(format!("up to {hi}")),
        (None, None) => None,
    }
}

#[cfg(test)]
#[path = "indicator_settings/tests.rs"]
mod tests;

#[cfg(test)]
#[path = "indicator_settings_tests.rs"]
mod hook_tests;
