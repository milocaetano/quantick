//! One canvas command, from a hand, a menu or the control plane, and the
//! owner's rules that apply it to a tab's canvas.
//!
//! The control plane parses its calls into a [`CanvasCommand`] and maps a
//! [`CanvasRefusal`] to its wire error; the window builds the same commands
//! from its menus, drops and chart windows.
use super::drag::{DropOutcome, FloatGesture, LIFT_PX, MIN_FLOAT_SIZE, open_panes};
use super::drop::{Corner, DockTarget, DropTarget, drop_guides};
use super::menu::{PaneMenuItem, RemoveAnswer};
use super::presets::{LayoutPreset, preset};
use super::seams::SeamAddress;
use super::state::remove_needs_confirm;
use super::state::{CanvasRefusal, CanvasState, FloatHost, FloatingPane, PaneMode};
use super::tree::{CanvasPoint, CanvasRect, PaneSlot, SplitAxis};
use super::widgets::{WidgetSpec, widget};

/// One canvas command, validated, for the owner to apply.
#[derive(Clone, Debug, PartialEq)]
pub enum CanvasCommand {
    PickLayout {
        preset_id: String,
    },
    Minimize {
        slot: PaneSlot,
    },
    Maximize {
        slot: PaneSlot,
    },
    Restore {
        slot: PaneSlot,
    },
    /// `confirm` stands for the trader's answer to the dialog a saved pane
    /// raises; the owner refuses an unconfirmed removal of a saved pane.
    Remove {
        slot: PaneSlot,
        confirm: bool,
    },
    AddWidget {
        widget_id: String,
    },
    Float {
        slot: PaneSlot,
        rect: Option<CanvasRect>,
    },
    Dock {
        slot: PaneSlot,
        target: DockTarget,
    },
    Park {
        slot: PaneSlot,
        corner: Corner,
    },
    PopOut {
        slot: PaneSlot,
        monitor: Option<String>,
        rect: Option<CanvasRect>,
    },
    Return {
        slot: PaneSlot,
    },
    /// `share` is already checked: finite and strictly between 0 and 1.
    Resize {
        slot: PaneSlot,
        axis: SplitAxis,
        share: f32,
    },
    /// The hand's drag of the seam after child `index` of the split at
    /// `path`, `travel` points; `travel` is already checked finite.
    SeamDrag {
        path: Vec<u32>,
        index: u32,
        travel: f32,
    },
}

impl CanvasCommand {
    /// The add menu's row `widget`, as `canvas.widget.add` takes it.
    #[must_use]
    pub fn add_widget(widget: &WidgetSpec) -> Self {
        let widget_id = widget.id.to_owned();
        Self::AddWidget { widget_id }
    }
}

/// A tab's canvas as the window draws it: its area, and whether the column
/// painter draws it. The tree's row share is the column painter's split, so
/// a width resize moves it; the stacked charts' heights are the painter's own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drawn {
    pub area: CanvasRect,
    pub columns: bool,
}

/// Where a chart popped out without a monitor named goes. Always present,
/// so a window saved on it never falls back to the canvas.
pub const PRIMARY_MONITOR: &str = "primary";

/// The preset a pick names on `state`, refused with `canvas.full` when the
/// panes it lays out and those left floating would pass the pane cap: the
/// pick would change nothing, and must not read as done.
pub fn pick_on(
    state: &CanvasState,
    preset_id: &str,
) -> Result<&'static LayoutPreset, CanvasRefusal> {
    let preset =
        preset(preset_id).ok_or_else(|| CanvasRefusal::UnknownPreset(preset_id.to_owned()))?;
    let mut trial = state.clone();
    if !trial.apply_preset(preset) && trial.preset() != Some(preset) {
        return Err(CanvasRefusal::Full);
    }
    Ok(preset)
}

impl CanvasState {
    /// Apply `command` to this canvas, `drawn` as the window draws it. An
    /// unconfirmed removal of a pane the `saved` workspace holds is refused,
    /// as the trader's dialog asks first, and so is a height resize on a
    /// column-painted tab. Answers whether the canvas changed and the slot
    /// acted on. A window whose pick lays out more than the model (a split,
    /// its painter) applies [`CanvasCommand::PickLayout`] itself.
    pub fn execute(
        &mut self,
        saved: Option<&CanvasState>,
        drawn: Drawn,
        command: CanvasCommand,
    ) -> Result<(bool, Option<PaneSlot>), CanvasRefusal> {
        if let CanvasCommand::Resize { axis, .. } = command
            && drawn.columns
            && axis == SplitAxis::Column
        {
            return Err(CanvasRefusal::ColumnHeights);
        }
        let area = drawn.area;
        if let CanvasCommand::Remove {
            slot,
            confirm: false,
        } = command
            && saved.is_some_and(|saved| remove_needs_confirm(saved, self, slot))
        {
            return Err(CanvasRefusal::ConfirmRequired(slot));
        }
        let on = |slot: PaneSlot| move |done: bool| (done, Some(slot));
        match command {
            CanvasCommand::PickLayout { preset_id } => {
                let preset = pick_on(self, &preset_id)?;
                Ok((self.apply_preset(preset), None))
            }
            CanvasCommand::Minimize { slot } => self.minimize(slot).map(on(slot)),
            CanvasCommand::Maximize { slot } => self.maximize(slot).map(on(slot)),
            CanvasCommand::Restore { slot } => {
                let railed = self.railed().contains(&slot);
                let done = self.restore(slot)?;
                // The column painter holds its own floors.
                if railed && !drawn.columns {
                    self.keep_floors(slot, area);
                }
                Ok((done, Some(slot)))
            }
            CanvasCommand::Remove { slot, .. } => self.remove(slot).map(on(slot)),
            CanvasCommand::AddWidget { widget_id } => match widget(&widget_id) {
                Some(WidgetSpec {
                    kind: Some(kind), ..
                }) => self.add(*kind, area).map(|slot| (true, Some(slot))),
                Some(_) => Err(CanvasRefusal::SurfaceOnly(widget_id)),
                None => Err(CanvasRefusal::UnknownWidget(widget_id)),
            },
            CanvasCommand::Float { slot, rect } => {
                let half = CanvasRect::new(0.0, 0.0, area.w / 2.0, area.h / 2.0);
                let rect = rect.unwrap_or_else(|| half.centred_in(area));
                self.float(slot, rect).map(on(slot))
            }
            CanvasCommand::Dock { slot, target } => self.dock(slot, target).map(on(slot)),
            CanvasCommand::Park { slot, corner } => self.park(slot, corner, area).map(on(slot)),
            CanvasCommand::PopOut {
                slot,
                monitor,
                rect,
            } => {
                let kept = self.floating().iter().find(|pane| pane.slot == slot);
                let kept = kept.map(|pane| match &pane.host {
                    FloatHost::Canvas { rect } | FloatHost::OsWindow { rect, .. } => *rect,
                });
                let rect = rect.or(kept).unwrap_or(area);
                let monitor = monitor.as_deref().unwrap_or(PRIMARY_MONITOR);
                self.pop_out(slot, monitor, rect).map(on(slot))
            }
            CanvasCommand::Return { slot } => self.return_to_canvas(slot, area).map(on(slot)),
            CanvasCommand::Resize { slot, axis, share } => {
                self.resize_pane(slot, axis, share, area).map(on(slot))
            }
            CanvasCommand::SeamDrag {
                path,
                index,
                travel,
            } => {
                // The pointer's own path: pressed, moved, released.
                let path = path.iter().map(|at| *at as usize).collect();
                let seam = SeamAddress {
                    path,
                    index: index as usize,
                };
                let (before, mut held) = (self.railed().clone(), None);
                let moved = self.step_seam_drag(&mut held, (&seam, travel, true), area);
                let flipped = before.symmetric_difference(self.railed()).next().copied();
                moved.map(|changed| (changed, flipped))
            }
        }
    }
}

/// The command a pane-maximize key (`F11`) takes, resolving `hovered` and
/// `focused` built-chart seats (`None` for the flow pane) through `seats`.
#[must_use]
pub fn toggle_maximize_seat(
    state: &CanvasState,
    seats: &mut super::bands::Seats,
    hovered: Option<Option<usize>>,
    focused: Option<usize>,
) -> Option<CanvasCommand> {
    let hovered = hovered.and_then(|seat| super::bands::seat_slot(state, seats, seat));
    let focused = super::bands::seat_slot(state, seats, focused);
    toggle_maximize(state, hovered, focused)
}

/// The command a pane-maximize key (`F11`) takes: restores the maximized
/// chart, or maximizes the docked chart under the pointer (falling back to
/// the focused one) when the canvas holds more than one pane.
#[must_use]
pub fn toggle_maximize(
    state: &CanvasState,
    hovered: Option<PaneSlot>,
    focused: Option<PaneSlot>,
) -> Option<CanvasCommand> {
    if let Some(slot) = state.maximized() {
        return Some(CanvasCommand::Restore { slot });
    }
    if state.panes().len() <= 1 {
        return None;
    }
    let slot = hovered.or(focused)?;
    (state.clone().maximize(slot) == Ok(true)).then_some(CanvasCommand::Maximize { slot })
}

/// What the window does after its canvas drew: the command `picked`, a ⋯
/// row or a strip's restore, takes, or, to remove a chart the `saved`
/// workspace holds, the dialog raised into `removing`; with nothing picked
/// and no dialog up, Esc restores a maximized chart. A dialog over a chart
/// the canvas no longer holds, or with no save behind it, is dropped.
#[must_use]
pub fn menu_step(
    picked: Option<(PaneSlot, PaneMenuItem)>,
    escape: bool,
    removing: &mut Option<PaneSlot>,
    state: &CanvasState,
    saved: Option<&CanvasState>,
) -> Option<CanvasCommand> {
    if removing.is_some_and(|slot| !state.holds(slot) || saved.is_none()) {
        *removing = None;
    }
    let Some((slot, item)) = picked else {
        let maximized = state.maximized().filter(|_| escape && removing.is_none());
        return maximized.map(|slot| CanvasCommand::Restore { slot });
    };
    Some(match item {
        PaneMenuItem::Minimize => CanvasCommand::Minimize { slot },
        PaneMenuItem::Maximize => CanvasCommand::Maximize { slot },
        PaneMenuItem::Restore => CanvasCommand::Restore { slot },
        PaneMenuItem::OpenInNewWindow => CanvasCommand::PopOut {
            slot,
            monitor: None,
            rect: None,
        },
        PaneMenuItem::ReturnToCanvas => CanvasCommand::Return { slot },
        PaneMenuItem::Float => CanvasCommand::Float { slot, rect: None },
        PaneMenuItem::Dock(edge) => CanvasCommand::Dock {
            slot,
            target: DockTarget::Canvas(edge),
        },
        PaneMenuItem::Remove
            if saved.is_some_and(|saved| remove_needs_confirm(saved, state, slot)) =>
        {
            *removing = Some(slot);
            return None;
        }
        PaneMenuItem::Remove => CanvasCommand::Remove {
            slot,
            confirm: true,
        },
    })
}

/// The command letting go of a held floating pane takes: `outcome` is the
/// canvas model's drop rule's answer. A pop-out's rectangle is in window
/// points; it moves by the window's desktop `origin`, and `monitor` names
/// the monitor holding it there.
#[must_use]
pub fn drop_act(
    slot: PaneSlot,
    outcome: DropOutcome,
    (x, y): (f32, f32),
    monitor: impl Fn(CanvasRect) -> Option<String>,
) -> CanvasCommand {
    match outcome {
        DropOutcome::Dock(target) => CanvasCommand::Dock { slot, target },
        DropOutcome::Park(corner) => CanvasCommand::Park { slot, corner },
        DropOutcome::Float(rect) => CanvasCommand::Float {
            slot,
            rect: Some(rect),
        },
        DropOutcome::PopOut(rect) => {
            let rect = CanvasRect::new(rect.x + x, rect.y + y, rect.w, rect.h);
            CanvasCommand::PopOut {
                slot,
                monitor: monitor(rect),
                rect: Some(rect),
            }
        }
    }
}

/// What a chart's own window asks for: closing it returns the chart to the
/// canvas; moving or resizing it keeps it out, at its new place, on the
/// monitor that now holds it.
#[must_use]
pub fn window_act(
    slot: PaneSlot,
    (moved, closed): (Option<(CanvasRect, Option<String>)>, bool),
) -> Option<CanvasCommand> {
    if closed {
        return Some(CanvasCommand::Return { slot });
    }
    let (rect, monitor) = moved?;
    Some(CanvasCommand::PopOut {
        slot,
        monitor,
        rect: Some(rect),
    })
}

/// Whether a chart's window now standing `at` has left `saved` by a point
/// or more on any side.
#[must_use]
pub fn moved(at: CanvasRect, saved: CanvasRect) -> bool {
    let deltas = [
        at.x - saved.x,
        at.y - saved.y,
        at.w - saved.w,
        at.h - saved.h,
    ];
    deltas.iter().any(|delta| delta.abs() >= 1.0)
}

/// Where a chart's window was last seen, and whether its place there was
/// already answered by [`settled`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SeenWindow {
    at: CanvasRect,
    answered: bool,
}

impl SeenWindow {
    /// A window that just opened at `at`.
    #[must_use]
    pub fn new(at: CanvasRect) -> Self {
        let answered = false;
        Self { at, answered }
    }
}

/// A chart window seen `at`, last seen at `seen`: where it settled, once it
/// stood still for a frame away from `saved`, so a drag saves once at its
/// end rather than every frame of it. A save that was refused leaves `saved`
/// behind; it is not asked again until the window moves.
pub fn settled(at: CanvasRect, seen: &mut SeenWindow, saved: CanvasRect) -> Option<CanvasRect> {
    let still = std::mem::replace(&mut seen.at, at) == at;
    let away = still && moved(at, saved);
    let answered = std::mem::replace(&mut seen.answered, away);
    (away && !answered).then_some(at)
}

/// A pop-out that named no place opens where the chart stands now, moved by
/// the window's desktop `origin`; every other command passes through.
#[must_use]
pub fn placed_pop_out(
    command: CanvasCommand,
    (state, area): (&CanvasState, CanvasRect),
    (x, y): (f32, f32),
    monitor_of: impl Fn(CanvasRect) -> Option<String>,
) -> CanvasCommand {
    let CanvasCommand::PopOut {
        slot,
        monitor,
        rect: None,
    } = command
    else {
        return command;
    };
    let floating = state.host(slot).and_then(|host| match host {
        FloatHost::Canvas { rect } => Some(*rect),
        FloatHost::OsWindow { .. } => None,
    });
    let rect = floating
        .or_else(|| stands(state, area, slot))
        .map(|rect| CanvasRect::new(rect.x + x, rect.y + y, rect.w, rect.h));
    let monitor = monitor.or_else(|| rect.and_then(&monitor_of));
    CanvasCommand::PopOut {
        slot,
        monitor,
        rect,
    }
}

/// The canvas's drop targets while a chart floats over it or is held, less
/// the held chart's own, as the canvas model's one drop rule lays them out:
/// each corner parks, each edge band docks, each docked chart's sides dock
/// beside it and its centre swaps. Answers each target's scene id, label,
/// place, the target itself and whether the pointer selects it.
#[must_use]
pub fn drop_targets(
    state: &CanvasState,
    area: CanvasRect,
    held: Option<PaneSlot>,
    pointer: Option<CanvasPoint>,
) -> Vec<(String, String, CanvasRect, DropTarget, bool)> {
    let over = |pane: &FloatingPane| matches!(pane.host, FloatHost::Canvas { .. });
    if held.is_none() && !state.floating().iter().any(over) {
        return Vec::new();
    }
    let zones = drop_guides(area, &open_panes(state, area, held), pointer);
    let named = |target| match target {
        DropTarget::Park(corner) => {
            let at = match corner {
                Corner::TopLeft => "top_left",
                Corner::TopRight => "top_right",
                Corner::BottomLeft => "bottom_left",
                Corner::BottomRight => "bottom_right",
            };
            let words = format!("Park in {}", at.replace('_', " "));
            Some((format!("canvas.park.{at}"), words))
        }
        DropTarget::Dock(DockTarget::Canvas(edge)) => {
            let at = edge.id();
            Some((format!("canvas.dock.{at}"), format!("Dock at {at}")))
        }
        DropTarget::Dock(DockTarget::Beside { slot, side }) => Some((
            format!("canvas.dock.beside.{slot}.{}", side.id()),
            format!("Dock beside chart {slot}, {}", side.id()),
        )),
        DropTarget::Dock(DockTarget::Swap(slot)) => Some((
            format!("canvas.dock.swap.{slot}"),
            format!("Swap with chart {slot}"),
        )),
        // A drop away from every zone floats: no zone of its own to publish.
        DropTarget::Float => None,
    };
    (zones.zones.into_iter())
        .filter_map(|(target, place)| {
            let (id, label) = named(target)?;
            Some((id, label, place, target, Some(target) == zones.selected))
        })
        .collect()
}

/// The widget surface an add names, which the window opens in a window of
/// its own rather than on the canvas.
#[must_use]
pub fn surface_widget(command: &CanvasCommand) -> Option<&'static str> {
    let CanvasCommand::AddWidget { widget_id } = command else {
        return None;
    };
    widget(widget_id)
        .filter(|widget| widget.kind.is_none())
        .map(|widget| widget.id)
}

/// What the remove dialog's `answer` does to `slot`; Cancel does nothing.
#[must_use]
pub fn confirmed(answer: RemoveAnswer, slot: PaneSlot) -> Option<CanvasCommand> {
    match answer {
        RemoveAnswer::MinimizeInstead => Some(CanvasCommand::Minimize { slot }),
        RemoveAnswer::Cancel => None,
        RemoveAnswer::Remove => Some(CanvasCommand::Remove {
            slot,
            confirm: true,
        }),
    }
}

/// The hold a drag on chart `slot`'s ⋯ takes, pressed at `press` with the
/// pointer now at `now`: none until the pointer has travelled [`LIFT_PX`],
/// so a slow click never moves the chart. A floating chart is held where it
/// floats; a docked one stays docked until the drop, so a swap trades two
/// places, and floats, if the drop floats it, at no more than half the
/// canvas each way, centred on the press. `None` for a chart that cannot
/// leave its place (the last docked one, or one in its own window, or one
/// folded to its strip).
#[must_use]
pub fn lifted(
    state: &CanvasState,
    area: CanvasRect,
    slot: Option<PaneSlot>,
    press: Option<(f32, f32)>,
    now: Option<(f32, f32)>,
) -> Option<FloatGesture> {
    let (slot, ((x, y), (to_x, to_y))) = slot.zip(press.zip(now))?;
    if (to_x - x).hypot(to_y - y) < LIFT_PX {
        return None;
    }
    let start = CanvasPoint::new(x, y);
    let held = |from| FloatGesture::Move { slot, from, start };
    if let Some(FloatHost::Canvas { rect }) = state.host(slot) {
        return Some(held(*rect));
    }
    if state.mode(slot) == Some(PaneMode::Minimized) {
        return None;
    }
    let stood = stands(state, area, slot)?;
    let (min_w, min_h) = MIN_FLOAT_SIZE;
    let w = stood.w.min(area.w / 2.0).max(min_w);
    let size = CanvasRect::new(0.0, 0.0, w, stood.h.min(area.h / 2.0).max(min_h));
    let from = size.centred_in(CanvasRect::new(x, y, 0.0, 0.0));
    state.clone().float(slot, from).ok()?;
    Some(held(from))
}

/// Where docked chart `slot` stands on a canvas laid over `area`.
fn stands(state: &CanvasState, area: CanvasRect, slot: PaneSlot) -> Option<CanvasRect> {
    let mut rects = state.rects(area).into_iter();
    rects.find(|(held, _)| *held == slot).map(|(_, rect)| rect)
}

/// A `QUANTICK_CANVAS_HOLD` value, `<slot>:<x>,<y>`, on `state`: once that
/// chart floats over the canvas, its grip held, and the share of the canvas
/// the pointer is pinned at.
#[must_use]
pub fn held_by_hook(state: &CanvasState, value: &str) -> Option<(FloatGesture, (f32, f32))> {
    let (slot, at) = value.split_once(':')?;
    let (x, y) = at.split_once(',')?;
    let share = |value: &str| {
        value
            .trim()
            .parse::<f32>()
            .ok()
            .filter(|v| (0.0..=1.5).contains(v))
    };
    let slot = slot.trim().parse().ok()?;
    let Some(FloatHost::Canvas { rect }) = state.host(slot) else {
        return None;
    };
    let start = CanvasPoint::new(rect.x + 10.0, rect.y + 10.0);
    let held = FloatGesture::Move {
        slot,
        from: *rect,
        start,
    };
    Some((held, (share(x)?, share(y)?)))
}
