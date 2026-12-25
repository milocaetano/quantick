//! Indicator library interaction policy over the authoritative stores picker.
use quantick_chart::indicator_views::IndicatorView;
use quantick_stores::{
    indicator_picker::{Category, Choice, Entry, Picker, Request},
    script_library::ScriptEntry,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActiveEntry {
    pub slot: u64,
    pub label: String,
    pub hidden: bool,
    pub errored: bool,
    pub stale: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Errored,
    Stale,
    Hidden,
    Running,
}
impl ActiveEntry {
    fn of(view: &IndicatorView) -> Self {
        Self {
            slot: view.slot.0,
            label: view.label().to_owned(),
            hidden: view.hidden,
            errored: view.error.is_some(),
            stale: view.stale.is_some(),
        }
    }
    pub fn status(&self) -> Status {
        if self.errored {
            Status::Errored
        } else if self.stale {
            Status::Stale
        } else if self.hidden {
            Status::Hidden
        } else {
            Status::Running
        }
    }
}
#[derive(Default)]
pub struct State {
    pub picker: Picker,
    pub entries: Vec<Entry>,
    pub active: Vec<ActiveEntry>,
    pub focus_requested: bool,
    /// The library row Enter adds and Ctrl+Enter opens; back to the first
    /// row on a new sitting, search or category. A list that only refreshes
    /// stays on the same indicator.
    pub selected: usize,
    scripts: Vec<ScriptEntry>,
    indicators: Vec<ActiveEntry>,
    projected: Option<Picker>,
}
impl State {
    /// The refresh before a draw: `target`'s indicators are listed only while
    /// the dialog is open, or when this draw `may_open` it.
    pub fn refresh(
        &self,
        target: (u64, u64),
        views: &[IndicatorView],
        scripts: &[ScriptEntry],
        may_open: bool,
    ) -> Intent {
        let open = may_open || self.picker.target.is_some();
        let views = if open { views } else { &[] };
        Intent::Refresh {
            target,
            scripts: scripts.to_vec(),
            active: views.iter().map(ActiveEntry::of).collect(),
        }
    }
    pub fn empty_message(&self) -> Option<&'static str> {
        if self.picker.category == Category::Active {
            self.active
                .is_empty()
                .then_some("No indicators on this chart match your search.")
        } else {
            self.entries
                .is_empty()
                .then_some("No indicators match your search.")
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActiveAction {
    ToggleHidden,
    Settings,
    Remove,
}
impl ActiveAction {
    pub fn hint(self) -> &'static str {
        match self {
            Self::ToggleHidden => "hide/show without removing (no recompute)",
            Self::Settings => "settings (applying recomputes from scratch)",
            Self::Remove => "remove this indicator",
        }
    }
}
pub enum Intent {
    Refresh {
        target: (u64, u64),
        scripts: Vec<ScriptEntry>,
        active: Vec<ActiveEntry>,
    },
    Open((u64, u64)),
    Close,
    Query(String),
    Category(Category),
    FocusHandled,
    SelectEntry(Choice),
    ViewSource(usize),
    /// Move the selected library row by this many rows, kept on the list.
    MoveSelection(isize),
    AddSelected,
    /// Open the selected row's source; a row with none does nothing.
    EditSelected,
    ActiveAction(u64, ActiveAction),
    Control {
        target: (u64, u64),
        scripts: Vec<ScriptEntry>,
        request: Request,
    },
}
#[derive(Debug, PartialEq, Eq)]
pub enum Effect {
    Add(Choice),
    ViewSource(String),
    Active(u64, ActiveAction),
}
/// A dialog edit goes through the owner's one transition, on the pane the
/// sitting holds; with no sitting there is nothing to edit.
fn edit(picker: &mut Picker, request: Request) {
    if let Some(target) = picker.target {
        picker.apply(target, request);
    }
}
fn add(state: &mut State, choice: Choice, effects: &mut Vec<Effect>) {
    if state.picker.target.is_some() && state.entries.iter().any(|entry| entry.choice == choice) {
        effects.push(Effect::Add(choice));
        state.picker.close();
    }
}
fn view_source(state: &mut State, index: usize, effects: &mut Vec<Effect>) {
    if state.picker.target.is_some()
        && (state.entries.iter()).any(|entry| entry.choice == Choice::Script(index))
    {
        effects.push(Effect::ViewSource(state.scripts[index].name.clone()));
        state.picker.close();
    }
}
/// Which indicator the selected row is, wherever a relisted library puts it:
/// a native's id or a script's file.
fn selected_key(state: &State) -> Option<String> {
    let entry = state.entries.get(state.selected)?;
    Some(row_key(&entry.choice, &state.scripts).to_owned())
}
fn row_key<'a>(choice: &Choice, scripts: &'a [ScriptEntry]) -> &'a str {
    match choice {
        Choice::Native(id) => id,
        Choice::Script(index) => &scripts[*index].name,
    }
}
/// Take the library as it is now, noting the selected row before its catalog
/// positions move.
fn relist(state: &mut State, scripts: Vec<ScriptEntry>, held: &mut Option<String>) -> bool {
    let changed = state.scripts != scripts;
    if changed {
        *held = selected_key(state);
        state.scripts = scripts;
    }
    changed
}
pub struct Model;
impl Model {
    /// Apply a control request through the same projection the dialog
    /// paints; answers the sitting and every entry matching it.
    pub fn control(
        state: &mut State,
        target: (u64, u64),
        scripts: &[ScriptEntry],
        request: Request,
    ) -> (Picker, Vec<Entry>) {
        <Self as crate::Model>::update(
            state,
            Intent::Control {
                target,
                scripts: scripts.to_vec(),
                request,
            },
        );
        (state.picker.clone(), state.entries.clone())
    }
}
impl crate::Model for Model {
    type State = State;
    type Intent = Intent;
    type Effects = Vec<Effect>;
    fn update(state: &mut State, intent: Intent) -> Vec<Effect> {
        let mut effects = Vec::new();
        let mut changed = false;
        let mut held = None;
        match intent {
            Intent::Refresh {
                target,
                scripts,
                active,
            } => {
                state.picker.retain_target(target);
                changed |= relist(state, scripts, &mut held);
                if state.indicators != active {
                    state.indicators = active;
                    changed = true;
                }
            }
            Intent::Open(target) => state.picker.apply(target, Request::Open),
            Intent::Close => edit(&mut state.picker, Request::Close),
            Intent::Query(query) => {
                let category = state.picker.category;
                edit(&mut state.picker, Request::Search { query, category });
            }
            Intent::Category(category) => {
                let query = state.picker.query.clone();
                edit(&mut state.picker, Request::Search { query, category });
            }
            Intent::FocusHandled => state.focus_requested = false,
            Intent::Control {
                target,
                scripts,
                request,
            } => {
                changed |= relist(state, scripts, &mut held);
                state.picker.apply(target, request);
            }
            Intent::SelectEntry(choice) => add(state, choice, &mut effects),
            Intent::ViewSource(index) => view_source(state, index, &mut effects),
            Intent::MoveSelection(step) => {
                let last = state.entries.len().saturating_sub(1);
                state.selected = state.selected.saturating_add_signed(step).min(last);
            }
            Intent::AddSelected => {
                if let Some(entry) = state.entries.get(state.selected) {
                    add(state, entry.choice.clone(), &mut effects);
                }
            }
            Intent::EditSelected => {
                if let Some(Choice::Script(index)) =
                    state.entries.get(state.selected).map(|entry| &entry.choice)
                {
                    view_source(state, *index, &mut effects);
                }
            }
            Intent::ActiveAction(slot, action) => {
                if state.picker.target.is_some()
                    && state.active.iter().any(|entry| entry.slot == slot)
                {
                    effects.push(Effect::Active(slot, action));
                    if action != ActiveAction::ToggleHidden {
                        state.picker.close();
                    }
                }
            }
        }
        state.focus_requested |= state.picker.take_focus();
        if state.picker.target.is_none() {
            state.focus_requested = false;
        }
        let new_search = state.projected.as_ref() != Some(&state.picker);
        if changed || new_search {
            state.entries = state.picker.entries(&state.scripts);
            state.active = state
                .indicators
                .iter()
                .filter(|entry| state.picker.matches(&entry.label))
                .cloned()
                .collect();
            state.projected = Some(state.picker.clone());
            if new_search {
                state.selected = 0;
            } else if let Some(held) = held {
                let row = |entry: &Entry| row_key(&entry.choice, &state.scripts) == held;
                state.selected = state.entries.iter().position(row).unwrap_or(0);
            }
        }
        effects
    }
}

#[cfg(test)]
#[path = "indicator_picker/tests.rs"]
mod tests;
