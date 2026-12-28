//! Global layout editors, and the door of each chart's layout strip; the host
//! validates targets and applies domain edits.
use quantick_chart::geometry::PixelRect;
use quantick_chart_interaction::pane::PaneSide;
use quantick_workspace::canvas_layout::STRIP_HEIGHT;
use quantick_workspace::layout_document::LayoutId;

use crate::layout_ops::PaneAt;

/// What a folded chart's handle keeps clear of above the time axis.
const HANDLE_CLEAR_PX: f32 = 22.0;
/// How long the open strip outlives the pointer or a pick, and how long after
/// an axis drag it stays shut, in seconds.
const LINGER_S: f64 = 0.4;
/// How often an open strip is redrawn on a still window, so it closes on time.
pub const DOOR_TICK: std::time::Duration = std::time::Duration::from_millis(100);

/// The bottom `height` of `chart`, inside it.
fn foot(chart: PixelRect, height: f32) -> PixelRect {
    PixelRect {
        top: (chart.bottom - height).max(chart.top),
        ..chart
    }
}

/// Where the open strip lies: over the foot of `chart` or of the indicator panes
/// under it, right above the `time` row its button stands in.
#[must_use]
pub fn strip_rect(chart: PixelRect, time: Option<PixelRect>) -> PixelRect {
    let bottom = time.map_or(chart.bottom, |time| time.top);
    foot(PixelRect { bottom, ..chart }, STRIP_HEIGHT)
}

/// The band a folded chart's handle keeps clear of along the foot of `pane`:
/// from a little above the `time` axis down, so it stands above that axis.
#[must_use]
pub fn handle_row(pane: PixelRect, time: Option<PixelRect>) -> PixelRect {
    PixelRect {
        top: time.map_or(pane.bottom, |time| time.top - HANDLE_CLEAR_PX),
        ..pane
    }
}

fn holds(rect: PixelRect, [x, y]: [f32; 2]) -> bool {
    (rect.left..=rect.right).contains(&x) && (rect.top..=rect.bottom).contains(&y)
}

/// What the strip asked for this frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StripAction {
    Switch(LayoutId),
    Create,
    BeginRename(LayoutId),
    CommitRename(LayoutId, String),
    CancelRename,
    Delete(LayoutId),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rename {
    pub tab: u64,
    pub pane: PaneSide,
    pub layout: LayoutId,
    pub draft: String,
}

#[derive(Debug, Default)]
pub struct State {
    rename: Option<Rename>,
    pending_delete: Option<LayoutId>,
    door: Door,
}

/// The drawn strips and the hand over them this frame.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StripFrame {
    /// Seconds on the window's clock.
    pub now: f64,
    /// Each drawn pane's: where it opens, and the layout it lights.
    pub strips: Vec<(PaneAt, PixelRect, LayoutId)>,
    /// Each of those panes' layout button.
    pub buttons: Vec<(PaneAt, PixelRect)>,
    /// Every pane's price and time axes.
    pub axes: Vec<PixelRect>,
    pub pointer: Option<[f32; 2]>,
    /// Where the button now held went down.
    pub press: Option<[f32; 2]>,
    /// A mouse button is down.
    pub held: bool,
    /// One went down this frame, though it may be up again.
    pub pressed: bool,
    /// A menu is open: the strip under it stays.
    pub menu: bool,
}

impl StripFrame {
    fn strip(&self, at: PaneAt) -> Option<(PixelRect, LayoutId)> {
        let found = self.strips.iter().find(|(pane, ..)| *pane == at);
        found.map(|(_, rect, lit)| (*rect, *lit))
    }

    /// Whether `at` is on the layout button of `pane`, or of any.
    fn on_button(&self, at: [f32; 2], pane: Option<PaneAt>) -> bool {
        let mut buttons = self.buttons.iter();
        buttons.any(|(own, rect)| pane.is_none_or(|pane| pane == *own) && holds(*rect, at))
    }

    /// Whether the button held went down on an axis, and not on a layout button there.
    fn on_axis(&self) -> bool {
        let press = self.press.filter(|_| self.held);
        press.is_some_and(|at| {
            self.axes.iter().any(|axis| holds(*axis, at)) && !self.on_button(at, None)
        })
    }
}

/// Which strip is open, and until when. View state: nothing saves it.
#[derive(Debug, Default)]
struct Door {
    open: Option<OpenStrip>,
    frame: StripFrame,
    /// When an axis was last held.
    axis_at: Option<f64>,
}

#[derive(Debug)]
struct OpenStrip {
    at: PaneAt,
    since: f64,
    /// The pointer has been on it: opened by a key, it waits for the hand.
    entered: bool,
    /// Its pane switched layout: it closes, once no second click can follow.
    picked: bool,
    /// Its `+` was pressed last frame: the switch that follows is no pick.
    created: bool,
    closes_at: Option<f64>,
}

impl Door {
    /// Open the strip of `at`, unless the pane has none, a button is down or
    /// an axis was just dragged.
    fn open(&mut self, at: PaneAt) -> bool {
        let now = self.frame.now;
        let dragged = self.axis_at.is_some_and(|last| now - last < LINGER_S);
        if self.frame.held || dragged || self.frame.strip(at).is_none() {
            return false;
        }
        if !self.stands(at) {
            self.stand(at, false);
        }
        true
    }

    /// A press on the layout button of `at`: opens its strip, or closes it, unless it
    /// only just opened and this is the second click of a double click.
    fn press(&mut self, at: PaneAt) -> bool {
        match &self.open {
            Some(open) if open.at == at => {
                if self.frame.now - open.since >= LINGER_S {
                    self.open = None;
                }
                false
            }
            _ => self.open(at),
        }
    }

    fn stands(&self, at: PaneAt) -> bool {
        self.open.as_ref().is_some_and(|open| open.at == at)
    }

    fn stand(&mut self, at: PaneAt, entered: bool) {
        self.open = Some(OpenStrip {
            at,
            since: self.frame.now,
            entered,
            picked: false,
            created: false,
            closes_at: None,
        });
    }

    fn follow(&mut self, frame: StripFrame, renaming: bool) {
        if frame.on_axis() {
            self.axis_at = Some(frame.now);
        }
        if let Some(open) = &mut self.open {
            let strip = frame.strip(open.at);
            let over = (frame.pointer.zip(strip)).is_some_and(|(at, (rect, _))| {
                holds(rect, at) || frame.on_button(at, Some(open.at))
            });
            open.entered |= over;
            let lit = |frame: &StripFrame| frame.strip(open.at).map(|(_, lit)| lit);
            let switched = lit(&frame) != lit(&self.frame);
            // The new layout lights by the next frame; a failed one never does.
            open.picked |= switched && !open.created;
            open.created = false;
            open.picked &= !renaming;
            let kept = over || frame.held || renaming || !open.entered;
            // A press on a picked strip, or its menu, restarts its time: the next
            // click of the same hand must not find the chart, where it could trade.
            let used = frame.menu || over && (frame.held || frame.pressed);
            if used || kept && !open.picked {
                open.closes_at = None;
            } else {
                open.closes_at.get_or_insert(frame.now + LINGER_S);
            }
            if strip.is_none() || open.closes_at.is_some_and(|at| at <= frame.now) {
                self.open = None;
            }
        }
        self.frame = frame;
    }
}

impl State {
    /// Whether the strip of `at` is open: asked for, or holding the rename box.
    #[must_use]
    pub fn strip_open(&self, at: PaneAt) -> bool {
        let renaming = self.rename.as_ref();
        self.door.stands(at) || renaming.is_some_and(|rename| (rename.tab, rename.pane) == at)
    }

    /// What the `actions` of the strip of `at` come to, each with its pane: just
    /// after it opened, a second quick click renames and adds nothing.
    pub fn take_strip(
        &mut self,
        (tab, side): PaneAt,
        mut actions: Vec<StripAction>,
    ) -> impl Iterator<Item = (u64, PaneSide, StripAction)> + use<> {
        if let Some(open) = &mut self.door.open {
            if self.door.frame.now - open.since < LINGER_S {
                actions.retain(|action| matches!(action, StripAction::Switch(_)));
            }
            open.created |= actions.contains(&StripAction::Create);
        }
        actions.into_iter().map(move |action| (tab, side, action))
    }

    pub fn rename(&self) -> Option<&Rename> {
        self.rename.as_ref()
    }

    pub fn pending_delete(&self) -> Option<LayoutId> {
        self.pending_delete
    }
}

#[derive(Debug)]
pub enum Intent {
    /// The host has verified both the layout and its addressed pane exist.
    BeginRename {
        tab: u64,
        pane: PaneSide,
        layout: LayoutId,
        name: String,
    },
    Edit(String),
    Finish {
        escaped: bool,
        enter: bool,
        lost_focus: bool,
    },
    /// An explicit external commit does not require an active inline editor.
    Commit {
        layout: LayoutId,
        name: String,
    },
    CancelRename,
    RequestDelete {
        layout: LayoutId,
        exists: bool,
    },
    AnswerDelete(bool),
    Reload,
    /// Once a frame, before the strips draw.
    StripFrame(StripFrame),
    /// Open the strip of this pane; answers [`Effects::Focus`] when it stands
    /// open, [`Effects::None`] when it may not open now.
    OpenStrip(PaneAt),
    /// The hand clicked this pane's layout button: it opens the strip as
    /// [`Self::OpenStrip`] does, or closes it.
    PressButton(PaneAt),
    CloseStrip,
}

impl Intent {
    /// The end of an inline rename, once a key or a lost focus asked for it.
    #[must_use]
    pub fn finish(escaped: bool, enter: bool, lost_focus: bool) -> Option<Self> {
        (escaped || enter || lost_focus).then_some(Self::Finish {
            escaped,
            enter,
            lost_focus,
        })
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub enum Effects {
    #[default]
    None,
    Rename {
        layout: LayoutId,
        name: String,
        target: Option<(u64, PaneSide)>,
    },
    Focus {
        tab: u64,
        pane: PaneSide,
    },
    Delete(LayoutId),
}

pub struct Model;
impl crate::Model for Model {
    type State = State;
    type Intent = Intent;
    type Effects = Effects;

    fn update(state: &mut State, intent: Intent) -> Effects {
        match intent {
            Intent::BeginRename {
                tab,
                pane,
                layout,
                name,
            } => {
                state.rename = Some(Rename {
                    tab,
                    pane,
                    layout,
                    draft: name,
                });
                // It types on the strip, which outlives it as a visited one.
                if !state.door.stands((tab, pane)) {
                    state.door.stand((tab, pane), true);
                }
            }
            Intent::Edit(text) => {
                if let Some(rename) = &mut state.rename {
                    rename.draft = text;
                }
            }
            Intent::Finish {
                escaped,
                enter,
                lost_focus,
            } => {
                if escaped {
                    if let Some(rename) = state.rename.take() {
                        return Effects::Focus {
                            tab: rename.tab,
                            pane: rename.pane,
                        };
                    }
                } else if (enter || lost_focus)
                    && let Some(rename) = state.rename.take()
                {
                    return Effects::Rename {
                        layout: rename.layout,
                        name: rename.draft,
                        target: Some((rename.tab, rename.pane)),
                    };
                }
            }
            Intent::Commit { layout, name } => {
                state.rename = None;
                return Effects::Rename {
                    layout,
                    name,
                    target: None,
                };
            }
            Intent::CancelRename => state.rename = None,
            Intent::RequestDelete { layout, exists } => {
                state.pending_delete = exists.then_some(layout);
            }
            Intent::AnswerDelete(confirm) => {
                if let Some(layout) = state.pending_delete.take()
                    && confirm
                {
                    return Effects::Delete(layout);
                }
            }
            Intent::Reload => {
                state.rename = None;
                state.pending_delete = None;
            }
            Intent::StripFrame(frame) => state.door.follow(frame, state.rename.is_some()),
            Intent::OpenStrip((tab, pane)) => {
                if state.door.open((tab, pane)) {
                    return Effects::Focus { tab, pane };
                }
            }
            Intent::PressButton((tab, pane)) => {
                if state.door.press((tab, pane)) {
                    return Effects::Focus { tab, pane };
                }
            }
            Intent::CloseStrip => state.door.open = None,
        }
        Effects::None
    }
}

#[cfg(test)]
#[path = "layout_dialogs/tests.rs"]
mod tests;
