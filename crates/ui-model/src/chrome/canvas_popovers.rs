//! One application-wide owner for the toolbar popovers.
use quantick_workspace::canvas::{CanvasCommand, LayoutPreset, WidgetSpec, preset};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Projection {
    pub add_open: bool,
    pub layout_open: bool,
}
#[derive(Debug, Default)]
pub struct State(Projection, crate::layout_picker::State);
impl State {
    pub fn projection(&self) -> Projection {
        self.0
    }
    /// The layout picker's hover, press, focus and confirmation.
    pub fn picker(&self) -> &crate::layout_picker::State {
        &self.1
    }
}
#[derive(Debug)]
pub enum Intent {
    ToggleAdd,
    ToggleLayout,
    SetAddOpen(bool),
    SetLayoutOpen(bool),
    DismissAdd {
        outside: bool,
        escaped: bool,
    },
    Pick {
        widget: &'static WidgetSpec,
        available: bool,
    },
    /// What the window saw over the open layout picker this frame.
    Layout(crate::layout_picker::Seen),
    /// A capture's staging, with the current layout and the clock: open the
    /// picker held past its confirmation, then `pick=<id>` picks a layout,
    /// `focus=<id>` rings a cell for the keyboard, `hover=<id>` and
    /// `press=<id>` hold a cell under a pointer that is not there.
    StageLayout(String, Option<&'static LayoutPreset>, u64),
    ToolbarHidden,
}
#[derive(Debug, Default, PartialEq)]
pub struct Effects(pub Option<CanvasCommand>);
pub struct Model;
impl crate::Model for Model {
    type State = State;
    type Intent = Intent;
    type Effects = Effects;
    fn update(state: &mut State, intent: Intent) -> Effects {
        let effects = match intent {
            Intent::Layout(seen) if state.0.layout_open => {
                let step = state.1.step(seen);
                state.0.layout_open &= !step.close;
                return pick_act(step.pick);
            }
            Intent::StageLayout(hook, current, now_ms) => {
                state.0.layout_open = true;
                state.1.held = true;
                let (word, id) = hook.split_once('=').unwrap_or((hook.as_str(), ""));
                let named = preset(id);
                state.1.focus = named.filter(|_| word == "focus");
                let cell = named.filter(|_| ["hover", "press"].contains(&word));
                state.1.hover = cell.map(crate::layout_picker::Target::Cell);
                state.1.pressed = state.1.hover.filter(|_| word == "press");
                let pick = named.filter(|named| word == "pick" && Some(*named) != current);
                if let Some(to) = pick {
                    let was = current;
                    state.1.changed = Some(crate::layout_picker::Changed {
                        to,
                        was,
                        at_ms: now_ms,
                    });
                }
                return pick_act(pick);
            }
            _ => layout_closed(state, intent),
        };
        if !state.0.layout_open {
            state.1 = crate::layout_picker::State::default();
        }
        effects
    }
}

/// The layouts a pass's `effects` picked, as the toolbar's one layout action.
pub fn picked(effects: Vec<crate::HostEffect>) -> Vec<crate::chrome_toolbar::Action> {
    let layout = |effect| match effect {
        crate::HostEffect::CanvasPopovers(Effects(Some(CanvasCommand::PickLayout {
            preset_id,
        }))) => preset(&preset_id),
        _ => None,
    };
    let picks = effects.into_iter().filter_map(layout);
    picks
        .map(crate::chrome_toolbar::Action::SetLayout)
        .collect()
}

/// The add menu's row `widget`, as the act `canvas.widget.add` takes.
fn add_act(widget: &WidgetSpec) -> CanvasCommand {
    let widget_id = widget.id.to_owned();
    CanvasCommand::AddWidget { widget_id }
}

/// A picked layout, as the act `canvas.layout.pick` takes.
fn pick_act(pick: Option<&'static LayoutPreset>) -> Effects {
    let preset_id = |preset: &LayoutPreset| preset.id.to_owned();
    Effects(pick.map(|pick| CanvasCommand::PickLayout {
        preset_id: preset_id(pick),
    }))
}

/// Every intent but the picker's own frame and staging.
fn layout_closed(state: &mut State, intent: Intent) -> Effects {
    match intent {
        Intent::ToggleAdd => state.0.add_open ^= true,
        Intent::ToggleLayout => state.0.layout_open ^= true,
        Intent::SetAddOpen(open) => state.0.add_open = open,
        Intent::SetLayoutOpen(open) => state.0.layout_open = open,
        Intent::DismissAdd { outside, escaped } => state.0.add_open &= !outside && !escaped,
        Intent::Pick { widget, available } => {
            if state.0.add_open && available {
                state.0.add_open = false;
                return Effects(Some(add_act(widget)));
            }
        }
        Intent::ToolbarHidden => state.0.layout_open = false,
        Intent::Layout(_) | Intent::StageLayout(..) => {}
    }
    Effects::default()
}

#[cfg(test)]
#[path = "canvas_popovers_tests.rs"]
mod canvas_popovers_tests;
