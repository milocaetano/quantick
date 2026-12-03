//! The workspace canvas's capabilities over a headless host port.
//!
//! The handler parses and validates each call into one [`CanvasAct`]; the host
//! applies it to the active tab's canvas (the model in
//! `quantick_workspace::canvas`) and answers the canvas as it stands after.
pub mod owner;
mod schema;

pub use schema::*;

use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec, dock_call};
use crate::lend::WorkspaceLender;
use crate::wire::workspace::{
    CanvasDimension, CanvasPaneDto, CanvasPaneKind, CanvasPaneMode, CanvasPlaceDto, CanvasSeamDto,
    CanvasView,
};
use quantick_control::{error::ControlError, registry::RegistryError};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::authority::{
    CANVAS_MODULE_ID, LAYOUT_PERMISSIONS, OBSERVE_PERMISSION_ID, Posture, READ, Spec, TRANSIENT,
};
use quantick_control_host::wire::canonical_f32;
use quantick_workspace::canvas::{
    self, CanvasRect, CanvasRefusal, CanvasState, Corner, DockTarget, DropOutcome, DropTarget,
    Edge, FloatGesture, FloatHost, LayoutPreset, PaneKind, PaneMenuItem, PaneMode, RemoveAnswer,
    SplitAxis, WidgetSpec,
};
use rust_decimal::{Decimal, prelude::ToPrimitive};
use serde::de::DeserializeOwned;
use serde_json::Value;

/// One canvas action, validated, for the host to apply.
#[derive(Clone, Debug, PartialEq)]
pub enum CanvasAct {
    PickLayout {
        preset_id: String,
    },
    Minimize {
        slot: u32,
    },
    Maximize {
        slot: u32,
    },
    Restore {
        slot: u32,
    },
    /// `confirm` stands for the trader's answer to the dialog a saved pane
    /// raises; the host refuses an unconfirmed removal of a saved pane.
    Remove {
        slot: u32,
        confirm: bool,
    },
    AddWidget {
        widget_id: String,
    },
    Float {
        slot: u32,
        rect: Option<CanvasRectDto>,
    },
    Dock {
        slot: u32,
        target: DockTarget,
    },
    Park {
        slot: u32,
        corner: CanvasCorner,
    },
    PopOut {
        slot: u32,
        monitor: Option<String>,
        rect: Option<CanvasRectDto>,
    },
    Return {
        slot: u32,
    },
    /// `share` is already checked: finite and strictly between 0 and 1.
    Resize {
        slot: u32,
        dimension: CanvasDimension,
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

/// A tab's canvas as the window draws it: its area, and whether the column
/// painter draws it. The tree's row share is the column painter's split, so
/// a width resize moves it; the stacked charts' heights are the painter's own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drawn {
    pub area: CanvasRect,
    pub columns: bool,
}

/// A height resize on a column-painted tab: its stacked charts' heights are
/// not the tree's.
fn column_heights() -> ControlError {
    let mut error = ControlError::invalid_request(
        "the column painter stacks these charts by its own heights: a tree height resize moves nothing on screen",
    );
    error.context.details = Some(serde_json::json!({ "refusal": "canvas.column_layout" }));
    error.context.next_steps =
        vec!["Move the boundary between stacked charts with layout.pane.resize_pair.".to_owned()];
    error
}

fn unavailable() -> ControlError {
    ControlError::invalid_request("the workspace canvas is unavailable")
}

/// What the window lends the canvas capabilities.
pub trait CanvasHost {
    /// The owner, borrowed for one call; `None` for a host without a canvas.
    fn canvas_owner(&mut self) -> Option<Box<dyn owner::CanvasOwner + '_>> {
        None
    }
    /// Open the window menu at the toolbar's list door; answers whether it is up.
    fn open_window_menu(&mut self) -> Result<bool, ControlError> {
        Ok(owner::lend(self)?.open_window_menu())
    }

    /// The active tab's layout picker, as the toolbar draws it.
    fn layout_picker(&mut self) -> Result<LayoutPickerResult, ControlError> {
        Ok(owner::lend(self)?.picker_read())
    }

    /// Apply `act` to the active tab's canvas and answer the canvas after.
    fn act_on_canvas(&mut self, act: CanvasAct) -> Result<CanvasResult, ControlError> {
        owner::answer(&mut *owner::lend(self)?, act)
    }
}

/// Every window that lends its calls lends its canvas.
impl<H: WorkspaceLender + ?Sized> CanvasHost for H
where
    for<'a> H::Calls<'a>: Into<Box<dyn owner::CanvasOwner + 'a>>,
{
    fn canvas_owner(&mut self) -> Option<Box<dyn owner::CanvasOwner + '_>> {
        Some(self.calls().into())
    }
}

/// Lent calls that are themselves the owner convert as they are.
impl<'a, T: owner::CanvasOwner + 'a> From<T> for Box<dyn owner::CanvasOwner + 'a> {
    fn from(owner: T) -> Self {
        Box::new(owner)
    }
}

/// Dock every canvas capability. The window menu is presentation and never
/// enters a replay's trace; the canvas edits are traced like layout edits.
pub fn register<H: CanvasHost + ?Sized, A: JournalAccess>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    dock_call::<WindowMenuInput, _, _>(registry)?;
    dock_call::<LayoutPickerInput, _, _>(registry)?;
    dock_call::<PickLayoutInput, _, _>(registry)?;
    dock_call::<OnSlot<0>, _, _>(registry)?;
    dock_call::<OnSlot<1>, _, _>(registry)?;
    dock_call::<OnSlot<2>, _, _>(registry)?;
    dock_call::<RemovePaneInput, _, _>(registry)?;
    dock_call::<AddWidgetInput, _, _>(registry)?;
    dock_call::<FloatPaneInput, _, _>(registry)?;
    dock_call::<DockPaneInput, _, _>(registry)?;
    dock_call::<ParkPaneInput, _, _>(registry)?;
    dock_call::<PopOutInput, _, _>(registry)?;
    dock_call::<OnSlot<3>, _, _>(registry)?;
    dock_call::<ResizePaneInput, _, _>(registry)?;
    dock_call::<SeamDragInput, _, _>(registry)
}

impl<H: CanvasHost + ?Sized> Call<H> for WindowMenuInput {
    type Input = Self;
    type Answer = WindowMenuResult;
    const SPEC: CallSpec = CallSpec::untraced(Spec {
        id: OPEN_WINDOW_MENU_CAPABILITY_ID,
        module: CANVAS_MODULE_ID,
        title: "Open the window menu",
        description: "Opens the window menu below the toolbar's list door, as a click on it does: the same rows as the title bar's menu, its submenus opening rightwards.",
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: Some("Opening an open menu leaves it open."),
        posture: Posture {
            cost: RESULT_MAX_BYTES,
            ..TRANSIENT
        },
        pagination: None,
    });

    fn run<A: JournalAccess>(
        _: Self,
        app: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<WindowMenuResult, ControlError> {
        let open = app.open_window_menu()?;
        Ok(WindowMenuResult { open })
    }
}

impl<H: CanvasHost + ?Sized> Call<H> for LayoutPickerInput {
    type Input = Self;
    type Answer = LayoutPickerResult;
    const SPEC: CallSpec = CallSpec::untraced(Spec {
        id: LAYOUT_PICKER_CAPABILITY_ID,
        module: CANVAS_MODULE_ID,
        title: "Read the layout picker",
        description: "Reads the active tab's layout picker as the toolbar's layout button draws it: the workspace, its save state (Saved: <layout> or Not saved · Ctrl+S), and every cell of the 4 x 4 grid with its preset id, display name, hint, group, row, column and whether the canvas draws it or the workspace saved it. While a pick confirms it also names Changed to <layout> and the preset Ctrl+Z restores. Pick a cell with canvas.layout.pick.",
        permissions: &[OBSERVE_PERMISSION_ID, "observe.workspace"],
        stale_input_safety: None,
        posture: Posture {
            cost: PICKER_MAX_BYTES,
            ..READ
        },
        pagination: None,
    });

    fn run<A: JournalAccess>(
        _: Self,
        app: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<LayoutPickerResult, ControlError> {
        app.layout_picker()
    }
}

impl<H: CanvasHost + ?Sized> Call<H> for PickLayoutInput {
    type Input = Self;
    type Answer = CanvasResult;
    const SPEC: CallSpec = canvas(
        PICK_LAYOUT_CAPABILITY_ID,
        "Pick a canvas layout",
        "Lays the docked charts out as a preset from the layout catalogue, as a cell of the layout popover does. Charts already docked keep their place where the preset has one of their kind; folds and maximize are cleared; floating charts stay.",
    );

    fn run<A: JournalAccess>(
        input: Self,
        app: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<CanvasResult, ControlError> {
        let preset_id = input.preset_id;
        app.act_on_canvas(CanvasAct::PickLayout { preset_id })
    }
}

/// The calls that take [`PaneInput`] alone, by index into [`ON_SLOT`].
pub struct OnSlot<const N: usize>;

/// The act a call on one slot takes.
type SlotAct = fn(u32) -> CanvasAct;

/// Minimize, maximize, restore and return: each one's spec and act.
const ON_SLOT: [(CallSpec, SlotAct); 4] = [
    (
        canvas(
            MINIMIZE_CAPABILITY_ID,
            "Minimize a chart",
            "Folds a docked chart to a strip at its edge; the other charts take the space. Never asks. The last unfolded chart is refused.",
        ),
        |slot| CanvasAct::Minimize { slot },
    ),
    (
        canvas(
            MAXIMIZE_CAPABILITY_ID,
            "Maximize a chart",
            "Fills the canvas with one docked chart until canvas.pane.restore, Esc or another maximize.",
        ),
        |slot| CanvasAct::Maximize { slot },
    ),
    (
        canvas(
            RESTORE_CAPABILITY_ID,
            "Restore a chart",
            "Unfolds a minimized chart, or brings a maximized one back to its place.",
        ),
        |slot| CanvasAct::Restore { slot },
    ),
    (
        canvas(
            RETURN_CAPABILITY_ID,
            "Return a chart to the canvas",
            "Brings a chart from its own window back over the canvas, floating and centred.",
        ),
        |slot| CanvasAct::Return { slot },
    ),
];

impl<H: CanvasHost + ?Sized, const N: usize> Call<H> for OnSlot<N> {
    type Input = PaneInput;
    type Answer = CanvasResult;
    const SPEC: CallSpec = ON_SLOT[N].0;

    fn run<A: JournalAccess>(
        input: PaneInput,
        app: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<CanvasResult, ControlError> {
        app.act_on_canvas(ON_SLOT[N].1(input.slot))
    }
}

impl<H: CanvasHost + ?Sized> Call<H> for RemovePaneInput {
    type Input = Self;
    type Answer = CanvasResult;
    const SPEC: CallSpec = canvas(
        REMOVE_CAPABILITY_ID,
        "Remove a chart",
        "Takes a chart off the canvas. When the saved workspace holds it the call is refused unless confirm is true, as the trader's dialog asks first. Removing the last flow chart lays the rest out as a TIMEFRAMES layout; the last docked chart stays.",
    );

    fn run<A: JournalAccess>(
        input: Self,
        app: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<CanvasResult, ControlError> {
        let RemovePaneInput { slot, confirm } = input;
        app.act_on_canvas(CanvasAct::Remove { slot, confirm })
    }
}

impl<H: CanvasHost + ?Sized> Call<H> for AddWidgetInput {
    type Input = Self;
    type Answer = CanvasResult;
    const SPEC: CallSpec = canvas(
        ADD_WIDGET_CAPABILITY_ID,
        "Add a widget",
        "Opens a new chart from the add menu's registry, floating and centred over the canvas. The result's slot names it.",
    );

    fn run<A: JournalAccess>(
        input: Self,
        app: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<CanvasResult, ControlError> {
        let AddWidgetInput { widget_id } = input;
        app.act_on_canvas(CanvasAct::AddWidget { widget_id })
    }
}

impl<H: CanvasHost + ?Sized> Call<H> for FloatPaneInput {
    type Input = Self;
    type Answer = CanvasResult;
    const SPEC: CallSpec = canvas(
        FLOAT_CAPABILITY_ID,
        "Float a chart",
        "Floats a chart over the canvas at rect: a docked chart leaves the layout, a floating one moves.",
    );

    fn run<A: JournalAccess>(
        input: Self,
        app: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<CanvasResult, ControlError> {
        let FloatPaneInput { slot, rect } = input;
        if let Some(rect) = rect {
            check_rect(rect)?;
        }
        app.act_on_canvas(CanvasAct::Float { slot, rect })
    }
}

impl<H: CanvasHost + ?Sized> Call<H> for DockPaneInput {
    type Input = Self;
    type Answer = CanvasResult;
    const SPEC: CallSpec = canvas(
        DOCK_CAPABILITY_ID,
        "Dock a chart",
        "Inserts a floating chart into the layout, as a drop does: at a canvas edge (edge), beside a docked chart (beside with side: it joins that chart's split along that side for a fair share, or that chart splits in half), or in a docked chart's place (swap_with: that chart floats where this one stood over the canvas; a chart in its own window cannot swap). A docked chart named in slot moves there instead, and swapping two docked charts trades their places. Name exactly one. The result names the preset the layout now matches, if any.",
    );

    fn run<A: JournalAccess>(
        input: Self,
        app: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<CanvasResult, ControlError> {
        let target = dock_target(&input)?;
        let slot = input.slot;
        app.act_on_canvas(CanvasAct::Dock { slot, target })
    }
}

/// The one place `input` names: an edge, a chart to dock beside with its
/// side, or a chart to swap with.
fn dock_target(input: &DockPaneInput) -> Result<DockTarget, ControlError> {
    match (input.edge, input.beside, input.side, input.swap_with) {
        (Some(edge), None, None, None) => Ok(DockTarget::Canvas(edge_of(edge))),
        (None, Some(slot), Some(side), None) => Ok(DockTarget::Beside {
            slot,
            side: edge_of(side),
        }),
        (None, None, None, Some(slot)) => Ok(DockTarget::Swap(slot)),
        _ => Err(ControlError::invalid_request(
            "name exactly one place: edge, beside with side, or swap_with",
        )),
    }
}

const fn edge_of(edge: CanvasEdge) -> Edge {
    match edge {
        CanvasEdge::Left => Edge::Left,
        CanvasEdge::Right => Edge::Right,
        CanvasEdge::Top => Edge::Top,
        CanvasEdge::Bottom => Edge::Bottom,
    }
}

impl<H: CanvasHost + ?Sized> Call<H> for ParkPaneInput {
    type Input = Self;
    type Answer = CanvasResult;
    const SPEC: CallSpec = canvas(
        PARK_CAPABILITY_ID,
        "Park a chart in a corner",
        "Snaps a chart floating over the canvas into a corner with a 12 px margin, keeping its size.",
    );

    fn run<A: JournalAccess>(
        input: Self,
        app: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<CanvasResult, ControlError> {
        let ParkPaneInput { slot, corner } = input;
        app.act_on_canvas(CanvasAct::Park { slot, corner })
    }
}

impl<H: CanvasHost + ?Sized> Call<H> for PopOutInput {
    type Input = Self;
    type Answer = CanvasResult;
    const SPEC: CallSpec = canvas(
        POP_OUT_CAPABILITY_ID,
        "Open a chart in its own window",
        "Moves a chart into its own OS window, as Open in new window does. It keeps its feed and its bars.",
    );

    fn run<A: JournalAccess>(
        input: Self,
        app: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<CanvasResult, ControlError> {
        let PopOutInput {
            slot,
            monitor,
            rect,
        } = input;
        if let Some(rect) = rect {
            check_rect(rect)?;
        }
        if monitor
            .as_deref()
            .is_some_and(|name| name.trim().is_empty())
        {
            return Err(ControlError::invalid_request("monitor names no monitor"));
        }
        app.act_on_canvas(CanvasAct::PopOut {
            slot,
            monitor,
            rect,
        })
    }
}

impl<H: CanvasHost + ?Sized> Call<H> for ResizePaneInput {
    type Input = Self;
    type Answer = CanvasResult;
    const SPEC: CallSpec = canvas(
        RESIZE_CAPABILITY_ID,
        "Resize a docked chart",
        "Moves the seam between a docked chart and its neighbour, as dragging the divider between them does: the chart's branch takes share (0..1, six places) of the nearest split along dimension, held to the minimum a drag keeps. The result's panes carry each chart's width_share and height_share.",
    );

    fn run<A: JournalAccess>(
        input: Self,
        app: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<CanvasResult, ControlError> {
        let ResizePaneInput {
            slot,
            dimension,
            share,
        } = input;
        let share = share_of(share.as_str())?;
        app.act_on_canvas(CanvasAct::Resize {
            slot,
            dimension,
            share,
        })
    }
}

impl<H: CanvasHost + ?Sized> Call<H> for SeamDragInput {
    type Input = Self;
    type Answer = CanvasResult;
    const SPEC: CallSpec = canvas(
        SEAM_DRAG_CAPABILITY_ID,
        "Drag a seam between docked charts",
        "Runs the hand's seam drag: the seam after child index of the split at path (workspace.summary lists each tab's canvas.seams with both) moves travel points; within the collapse threshold of the pair's edge that side folds to its rail (the result's panes read railed), and travel back past it from a rail reopens it. slot names the first chart that folded or reopened. Refused with canvas.no_seam while a chart is maximized or the seam does not exist.",
    );

    fn run<A: JournalAccess>(
        input: Self,
        app: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<CanvasResult, ControlError> {
        let SeamDragInput {
            path,
            index,
            travel,
        } = input;
        let travel: Decimal = (travel.as_str().parse())
            .map_err(|error| ControlError::invalid_request(format!("travel: {error}")))?;
        if travel.scale() > SHARE_DECIMAL_PLACES || travel.abs() > Decimal::from(MAX_SEAM_TRAVEL_PT)
        {
            return Err(ControlError::invalid_request(format!(
                "travel must be at most {MAX_SEAM_TRAVEL_PT} points either way, with at most six decimal places"
            )));
        }
        let travel = travel.to_f32().unwrap_or_default();
        app.act_on_canvas(CanvasAct::SeamDrag {
            path,
            index,
            travel,
        })
    }
}

/// A share a resize can take: strictly between 0 and 1, at most
/// [`SHARE_DECIMAL_PLACES`] places, so what is sent is what reads back.
fn share_of(text: &str) -> Result<f32, ControlError> {
    let share: Decimal = text
        .parse()
        .map_err(|error| ControlError::invalid_request(format!("share: {error}")))?;
    if share.scale() > SHARE_DECIMAL_PLACES || share <= Decimal::ZERO || share >= Decimal::ONE {
        return Err(ControlError::invalid_request(
            "share must be strictly between 0 and 1 with at most six decimal places",
        ));
    }
    share
        .to_f32()
        .ok_or_else(|| ControlError::invalid_request("share is out of range"))
}

/// A rectangle a pane can be shown in: finite, with a positive size.
fn check_rect(rect: CanvasRectDto) -> Result<(), ControlError> {
    let finite = [rect.x, rect.y, rect.w, rect.h]
        .iter()
        .all(|v| v.is_finite());
    if finite && rect.w > 0.0 && rect.h > 0.0 {
        Ok(())
    } else {
        Err(ControlError::invalid_request(
            "rect needs finite coordinates and a positive width and height",
        ))
    }
}

/// Where a chart popped out without a monitor named goes. Always present,
/// so a window saved on it never falls back to the canvas.
pub const PRIMARY_MONITOR: &str = "primary";

fn refused(refusal: &CanvasRefusal) -> ControlError {
    let mut error = ControlError::invalid_request(refusal.to_string());
    error.context.details = Some(serde_json::json!({ "refusal": refusal.code() }));
    error
}

/// The preset a pick names, or the refusal the wire reads.
pub fn picked(preset_id: &str) -> Result<&'static LayoutPreset, ControlError> {
    canvas::preset(preset_id)
        .ok_or_else(|| refused(&CanvasRefusal::UnknownPreset(preset_id.to_owned())))
}

/// The preset a pick names on `state`, refused with `canvas.full` when the
/// panes it lays out and those left floating would pass the pane cap: the
/// pick would change nothing, and must not read as done.
pub fn pick_on(
    state: &CanvasState,
    preset_id: &str,
) -> Result<&'static LayoutPreset, ControlError> {
    let preset = picked(preset_id)?;
    let mut trial = state.clone();
    if !trial.apply_preset(preset) && trial.preset() != Some(preset) {
        return Err(refused(&CanvasRefusal::Full));
    }
    Ok(preset)
}

/// Apply `act` to `state`, a canvas `drawn` as the window draws it. An
/// unconfirmed removal of a pane the `saved` workspace holds is refused, as
/// the trader's dialog asks first, and so is a height resize on a
/// column-painted tab. Answers whether the canvas changed and the slot acted
/// on. A window whose pick lays out more than the model (a
/// split, its painter) applies [`CanvasAct::PickLayout`] itself.
pub fn act(
    state: &mut CanvasState,
    saved: Option<&CanvasState>,
    drawn: Drawn,
    act: CanvasAct,
) -> Result<(bool, Option<u32>), ControlError> {
    let height = matches!(
        act,
        CanvasAct::Resize {
            dimension: CanvasDimension::Height,
            ..
        }
    );
    if drawn.columns && height {
        return Err(column_heights());
    }
    let area = drawn.area;
    if let CanvasAct::Remove {
        slot,
        confirm: false,
    } = act
        && saved.is_some_and(|saved| canvas::remove_needs_confirm(saved, state, slot))
    {
        let mut error = ControlError::invalid_request(format!(
            "the saved workspace holds chart {slot}: remove it with confirm true, as the trader's dialog asks first"
        ));
        error.context.details = Some(serde_json::json!({ "refusal": "canvas.confirm_required" }));
        return Err(error);
    }
    let rect_of = |dto: CanvasRectDto| CanvasRect::new(dto.x, dto.y, dto.w, dto.h);
    let on = |slot: u32| move |done: bool| (done, Some(slot));
    let acted = match act {
        CanvasAct::PickLayout { preset_id } => {
            let preset = pick_on(state, &preset_id)?;
            Ok((state.apply_preset(preset), None))
        }
        CanvasAct::Minimize { slot } => state.minimize(slot).map(on(slot)),
        CanvasAct::Maximize { slot } => state.maximize(slot).map(on(slot)),
        CanvasAct::Restore { slot } => state.restore(slot).map(on(slot)),
        CanvasAct::Remove { slot, .. } => state.remove(slot).map(on(slot)),
        CanvasAct::AddWidget { widget_id } => match canvas::widget(&widget_id) {
            Some(WidgetSpec {
                kind: Some(kind), ..
            }) => state.add(*kind, area).map(|slot| (true, Some(slot))),
            Some(_) => {
                return Err(ControlError::invalid_request(format!(
                    "{widget_id} opens in a window of its own, which this host does not draw"
                )));
            }
            None => Err(CanvasRefusal::UnknownWidget(widget_id)),
        },
        CanvasAct::Float { slot, rect } => {
            let half = CanvasRect::new(0.0, 0.0, area.w / 2.0, area.h / 2.0);
            let rect = rect.map_or_else(|| half.centred_in(area), rect_of);
            state.float(slot, rect).map(on(slot))
        }
        CanvasAct::Dock { slot, target } => state.dock(slot, target).map(on(slot)),
        CanvasAct::Park { slot, corner } => {
            let corner = match corner {
                CanvasCorner::TopLeft => Corner::TopLeft,
                CanvasCorner::TopRight => Corner::TopRight,
                CanvasCorner::BottomLeft => Corner::BottomLeft,
                CanvasCorner::BottomRight => Corner::BottomRight,
            };
            state.park(slot, corner, area).map(on(slot))
        }
        CanvasAct::PopOut {
            slot,
            monitor,
            rect,
        } => {
            let kept = state.floating().iter().find(|pane| pane.slot == slot);
            let kept = kept.map(|pane| match &pane.host {
                FloatHost::Canvas { rect } | FloatHost::OsWindow { rect, .. } => *rect,
            });
            let rect = rect.map(rect_of).or(kept).unwrap_or(area);
            let monitor = monitor.as_deref().unwrap_or(PRIMARY_MONITOR);
            state.pop_out(slot, monitor, rect).map(on(slot))
        }
        CanvasAct::Return { slot } => state.return_to_canvas(slot, area).map(on(slot)),
        CanvasAct::Resize {
            slot,
            dimension,
            share,
        } => state
            .resize_pane(slot, axis_of(dimension), share, area)
            .map(on(slot)),
        CanvasAct::SeamDrag {
            path,
            index,
            travel,
        } => {
            // The pointer's own path: pressed, moved, released.
            let path = path.iter().map(|at| *at as usize).collect();
            let seam = canvas::SeamAddress {
                path,
                index: index as usize,
            };
            let (before, mut held) = (state.railed().clone(), None);
            let moved = state.step_seam_drag(&mut held, (&seam, travel, true), area);
            let flipped = before.symmetric_difference(state.railed()).next().copied();
            moved.map(|changed| (changed, flipped))
        }
    };
    acted.map_err(|refusal| refused(&refusal))
}

const fn axis_of(dimension: CanvasDimension) -> SplitAxis {
    match dimension {
        CanvasDimension::Width => SplitAxis::Row,
        CanvasDimension::Height => SplitAxis::Column,
    }
}

/// What the window does after its canvas drew: the act `picked`, a ⋯ row
/// or a strip's restore, takes, or, to remove a chart the `saved` workspace
/// holds, the dialog raised into `removing`; with nothing picked and no
/// dialog up, Esc restores a maximized chart. A dialog over a chart the
/// canvas no longer holds, or with no save behind it, is dropped.
#[must_use]
pub fn menu_step(
    picked: Option<(u32, PaneMenuItem)>,
    escape: bool,
    removing: &mut Option<u32>,
    state: &CanvasState,
    saved: Option<&CanvasState>,
) -> Option<CanvasAct> {
    if removing.is_some_and(|slot| !state.holds(slot) || saved.is_none()) {
        *removing = None;
    }
    let Some((slot, item)) = picked else {
        let maximized = state.maximized().filter(|_| escape && removing.is_none());
        return maximized.map(|slot| CanvasAct::Restore { slot });
    };
    Some(match item {
        PaneMenuItem::Minimize => CanvasAct::Minimize { slot },
        PaneMenuItem::Maximize => CanvasAct::Maximize { slot },
        PaneMenuItem::Restore => CanvasAct::Restore { slot },
        PaneMenuItem::OpenInNewWindow => CanvasAct::PopOut {
            slot,
            monitor: None,
            rect: None,
        },
        PaneMenuItem::ReturnToCanvas => CanvasAct::Return { slot },
        PaneMenuItem::Float => CanvasAct::Float { slot, rect: None },
        PaneMenuItem::Dock(edge) => CanvasAct::Dock {
            slot,
            target: DockTarget::Canvas(edge),
        },
        PaneMenuItem::Remove
            if saved.is_some_and(|saved| canvas::remove_needs_confirm(saved, state, slot)) =>
        {
            *removing = Some(slot);
            return None;
        }
        PaneMenuItem::Remove => CanvasAct::Remove {
            slot,
            confirm: true,
        },
    })
}

/// The capability that does what `item` does.
#[must_use]
pub const fn item_capability(item: PaneMenuItem) -> &'static str {
    match item {
        PaneMenuItem::Minimize => MINIMIZE_CAPABILITY_ID,
        PaneMenuItem::Maximize => MAXIMIZE_CAPABILITY_ID,
        PaneMenuItem::Restore => RESTORE_CAPABILITY_ID,
        PaneMenuItem::OpenInNewWindow => POP_OUT_CAPABILITY_ID,
        PaneMenuItem::ReturnToCanvas => RETURN_CAPABILITY_ID,
        PaneMenuItem::Float => FLOAT_CAPABILITY_ID,
        PaneMenuItem::Dock(_) => DOCK_CAPABILITY_ID,
        PaneMenuItem::Remove => REMOVE_CAPABILITY_ID,
    }
}

fn dto(rect: CanvasRect) -> CanvasRectDto {
    CanvasRectDto {
        x: rect.x,
        y: rect.y,
        w: rect.w,
        h: rect.h,
    }
}

/// The act letting go of a held floating pane takes: `outcome` is the
/// canvas model's drop rule's answer. A pop-out's rectangle is in window
/// points; it moves by the window's desktop `origin`, and `monitor` names
/// the monitor holding it there.
#[must_use]
pub fn drop_act(
    slot: u32,
    outcome: DropOutcome,
    (x, y): (f32, f32),
    monitor: impl Fn(CanvasRect) -> Option<String>,
) -> CanvasAct {
    match outcome {
        DropOutcome::Dock(target) => CanvasAct::Dock { slot, target },
        DropOutcome::Park(corner) => CanvasAct::Park {
            slot,
            corner: match corner {
                Corner::TopLeft => CanvasCorner::TopLeft,
                Corner::TopRight => CanvasCorner::TopRight,
                Corner::BottomLeft => CanvasCorner::BottomLeft,
                Corner::BottomRight => CanvasCorner::BottomRight,
            },
        },
        DropOutcome::Float(rect) => CanvasAct::Float {
            slot,
            rect: Some(dto(rect)),
        },
        DropOutcome::PopOut(rect) => {
            let rect = CanvasRect::new(rect.x + x, rect.y + y, rect.w, rect.h);
            CanvasAct::PopOut {
                slot,
                monitor: monitor(rect),
                rect: Some(dto(rect)),
            }
        }
    }
}

/// What a chart's own window asks for: closing it returns the chart to the
/// canvas; moving or resizing it keeps it out, at its new place, on the
/// monitor that now holds it.
#[must_use]
pub fn window_act(
    slot: u32,
    (moved, closed): (Option<(CanvasRect, Option<String>)>, bool),
) -> Option<CanvasAct> {
    if closed {
        return Some(CanvasAct::Return { slot });
    }
    let (rect, monitor) = moved?;
    let rect = Some(dto(rect));
    Some(CanvasAct::PopOut {
        slot,
        monitor,
        rect,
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

/// A chart window seen `at`, last seen at `seen`: where it settled, once it
/// stood still for a frame away from `saved`, so a drag saves once at its
/// end rather than every frame of it.
pub fn settled(at: CanvasRect, seen: &mut CanvasRect, saved: CanvasRect) -> Option<CanvasRect> {
    let still = std::mem::replace(seen, at) == at;
    (still && moved(at, saved)).then_some(at)
}

/// A pop-out that named no place opens where the chart stands now, moved by
/// the window's desktop `origin`; every other act passes through.
#[must_use]
pub fn placed_pop_out(
    act: CanvasAct,
    (state, area): (&CanvasState, CanvasRect),
    (x, y): (f32, f32),
    monitor_of: impl Fn(CanvasRect) -> Option<String>,
) -> CanvasAct {
    let CanvasAct::PopOut {
        slot,
        monitor,
        rect: None,
    } = act
    else {
        return act;
    };
    let floating = state.host(slot).and_then(|host| match host {
        FloatHost::Canvas { rect } => Some(*rect),
        FloatHost::OsWindow { .. } => None,
    });
    let docked = state
        .rects(area)
        .into_iter()
        .find(|(held, _)| *held == slot);
    let rect = floating
        .or(docked.map(|(_, rect)| rect))
        .map(|rect| CanvasRect::new(rect.x + x, rect.y + y, rect.w, rect.h));
    let monitor = monitor.or_else(|| rect.and_then(&monitor_of));
    CanvasAct::PopOut {
        slot,
        monitor,
        rect: rect.map(dto),
    }
}

/// The canvas's drop targets while a chart floats over it or is held, less
/// the held chart's own, as the canvas
/// model's one drop rule lays them out: each corner parks, each edge band
/// docks, each docked chart's sides dock beside it and its centre swaps.
/// Answers each target's scene id, label, place and the capability that
/// does what a drop there does.
#[must_use]
pub fn drop_targets(
    state: &CanvasState,
    area: CanvasRect,
    held: Option<u32>,
    pointer: Option<canvas::CanvasPoint>,
) -> Vec<(String, String, CanvasRect, &'static str, bool)> {
    let over = |pane: &canvas::FloatingPane| matches!(pane.host, FloatHost::Canvas { .. });
    if held.is_none() && !state.floating().iter().any(over) {
        return Vec::new();
    }
    let zones = canvas::drop_guides(area, &canvas::open_panes(state, area, held), pointer);
    let named = |target| match target {
        DropTarget::Park(corner) => {
            let at = match corner {
                Corner::TopLeft => "top_left",
                Corner::TopRight => "top_right",
                Corner::BottomLeft => "bottom_left",
                Corner::BottomRight => "bottom_right",
            };
            let words = format!("Park in {}", at.replace('_', " "));
            Some((format!("canvas.park.{at}"), words, PARK_CAPABILITY_ID))
        }
        DropTarget::Dock(DockTarget::Canvas(edge)) => {
            let at = edge.id();
            Some((
                format!("canvas.dock.{at}"),
                format!("Dock at {at}"),
                DOCK_CAPABILITY_ID,
            ))
        }
        DropTarget::Dock(DockTarget::Beside { slot, side }) => Some((
            format!("canvas.dock.beside.{slot}.{}", side.id()),
            format!("Dock beside chart {slot}, {}", side.id()),
            DOCK_CAPABILITY_ID,
        )),
        DropTarget::Dock(DockTarget::Swap(slot)) => Some((
            format!("canvas.dock.swap.{slot}"),
            format!("Swap with chart {slot}"),
            DOCK_CAPABILITY_ID,
        )),
        // A drop away from every zone floats: no zone of its own to publish.
        DropTarget::Float => None,
    };
    (zones.zones.into_iter())
        .filter_map(|(target, place)| {
            let (id, label, capability) = named(target)?;
            Some((id, label, place, capability, Some(target) == zones.selected))
        })
        .collect()
}

/// The widget surface an add names, which the window opens in a window of
/// its own rather than on the canvas.
#[must_use]
pub fn surface_widget(act: &CanvasAct) -> Option<&'static str> {
    let CanvasAct::AddWidget { widget_id } = act else {
        return None;
    };
    canvas::widget(widget_id)
        .filter(|widget| widget.kind.is_none())
        .map(|widget| widget.id)
}

/// The add menu's capability, and the act its row `widget` takes.
#[must_use]
pub fn add_act(widget: &WidgetSpec) -> (&'static str, CanvasAct) {
    let widget_id = widget.id.to_owned();
    (ADD_WIDGET_CAPABILITY_ID, CanvasAct::AddWidget { widget_id })
}

/// The capability a dialog answer runs; Cancel runs none.
#[must_use]
pub const fn answer_capability(answer: RemoveAnswer) -> Option<&'static str> {
    match answer {
        RemoveAnswer::MinimizeInstead => Some(MINIMIZE_CAPABILITY_ID),
        RemoveAnswer::Cancel => None,
        RemoveAnswer::Remove => Some(REMOVE_CAPABILITY_ID),
    }
}

/// What the remove dialog's `answer` does to `slot`; Cancel does nothing.
#[must_use]
pub fn confirmed(answer: RemoveAnswer, slot: u32) -> Option<CanvasAct> {
    match answer {
        RemoveAnswer::MinimizeInstead => Some(CanvasAct::Minimize { slot }),
        RemoveAnswer::Cancel => None,
        RemoveAnswer::Remove => Some(CanvasAct::Remove {
            slot,
            confirm: true,
        }),
    }
}

/// The answer to a canvas act: whether it changed, the slot, and the canvas
/// after, with whether its workspace now differs from the save.
#[must_use]
pub fn result(
    state: &CanvasState,
    changed: bool,
    slot: Option<u32>,
    unsaved: bool,
    drawn: Drawn,
) -> CanvasResult {
    let view = view(state, drawn);
    CanvasResult {
        changed,
        slot,
        preset_id: view.preset_id,
        unsaved,
        panes: view.panes,
    }
}

/// One tab's canvas as the wire reads it, `drawn` as the window draws it.
#[must_use]
pub fn view(state: &CanvasState, drawn: Drawn) -> CanvasView {
    let panes = (state.panes().into_iter())
        .map(|(slot, kind, mode)| CanvasPaneDto {
            width_share: share_on(state, slot, CanvasDimension::Width, drawn),
            height_share: share_on(state, slot, CanvasDimension::Height, drawn),
            slot,
            railed: state.railed().contains(&slot),
            kind: match kind {
                PaneKind::Time => CanvasPaneKind::Time,
                _ => CanvasPaneKind::Flow,
            },
            mode: match mode {
                PaneMode::Docked => CanvasPaneMode::Docked,
                PaneMode::Minimized => CanvasPaneMode::Minimized,
                PaneMode::Maximized => CanvasPaneMode::Maximized,
                PaneMode::Floating => CanvasPaneMode::Floating,
                PaneMode::OsWindow => CanvasPaneMode::OsWindow,
            },
        })
        .collect();
    let floating = (state.floating().iter())
        .map(|pane| {
            let (monitor, rect) = match &pane.host {
                FloatHost::Canvas { rect } => (None, rect),
                FloatHost::OsWindow { monitor, rect } => (Some(monitor.clone()), rect),
            };
            let point = |value: f32| value.round() as i32;
            CanvasPlaceDto {
                slot: pane.slot,
                monitor,
                x: point(rect.x),
                y: point(rect.y),
                w: point(rect.w),
                h: point(rect.h),
            }
        })
        .collect();
    let seams = canvas::tree_seams(state, drawn.area, canvas::CANVAS_DIVIDER_PX).into_iter();
    let seams = seams.map(|seam| CanvasSeamDto {
        path: seam.address.path.iter().map(|at| *at as u32).collect(),
        index: seam.address.index as u32,
        dimension: match seam.axis {
            SplitAxis::Row => CanvasDimension::Width,
            SplitAxis::Column => CanvasDimension::Height,
        },
        resizable: seam.resizable,
        rail_slot: seam.rail.map(|rail| rail.slot),
    });
    CanvasView {
        preset_id: state.preset().map(|preset| preset.id.to_owned()),
        panes,
        floating,
        seams: seams.collect(),
    }
}

/// `slot`'s share along `dimension` as the screen shows it, as the wire
/// writes it; no height on a column-painted tab, whose stack is its own.
fn share_on(
    state: &CanvasState,
    slot: u32,
    dimension: CanvasDimension,
    drawn: Drawn,
) -> Option<quantick_control::wire::CanonicalDecimal> {
    if drawn.columns && dimension == CanvasDimension::Height {
        return None;
    }
    let share = state.pane_share(slot, axis_of(dimension), drawn.area)?;
    canonical_f32(share, SHARE_DECIMAL_PLACES)
}

/// A `QUANTICK_CANVAS_ACTS` value: canvas acts split by `;`, each
/// `add:<widget>`, `float:<slot>`, `dock:<slot>:<edge>`,
/// `dock:<slot>:beside:<slot>:<side>`, `dock:<slot>:swap:<slot>`,
/// `park:<slot>:<corner>`, `pop_out:<slot>`, `return:<slot>`,
/// `minimize:<slot>`, `maximize:<slot>`, `restore:<slot>`, `remove:<slot>`
/// or `resize:<slot>:<dimension>:<share>`, edges, corners and dimensions
/// as the wire names them. An act that does not parse is left out.
#[must_use]
pub fn hook_acts(value: &str) -> Vec<CanvasAct> {
    fn named<T: DeserializeOwned>(word: &str) -> Option<T> {
        serde_json::from_value(Value::String(word.trim().to_owned())).ok()
    }
    let one = |act: &str| -> Option<CanvasAct> {
        let mut words = act.trim().split(':');
        let verb = words.next()?;
        if verb == "add" {
            let widget_id = words.next()?.trim().to_owned();
            return Some(CanvasAct::AddWidget { widget_id });
        }
        let slot: u32 = words.next()?.trim().parse().ok()?;
        Some(match (verb, words.next()) {
            ("float", None) => CanvasAct::Float { slot, rect: None },
            ("dock", Some(place)) => CanvasAct::Dock {
                slot,
                target: match place.trim() {
                    "beside" => DockTarget::Beside {
                        slot: words.next()?.trim().parse().ok()?,
                        side: edge_of(named(words.next()?)?),
                    },
                    "swap" => DockTarget::Swap(words.next()?.trim().parse().ok()?),
                    edge => DockTarget::Canvas(edge_of(named(edge)?)),
                },
            },
            ("park", Some(corner)) => CanvasAct::Park {
                slot,
                corner: named(corner)?,
            },
            ("pop_out", None) => CanvasAct::PopOut {
                slot,
                monitor: None,
                rect: None,
            },
            ("return", None) => CanvasAct::Return { slot },
            ("minimize", None) => CanvasAct::Minimize { slot },
            ("maximize", None) => CanvasAct::Maximize { slot },
            ("restore", None) => CanvasAct::Restore { slot },
            ("remove", None) => CanvasAct::Remove {
                slot,
                confirm: true,
            },
            ("resize", Some(dimension)) => CanvasAct::Resize {
                slot,
                dimension: named(dimension)?,
                share: share_of(words.next()?.trim()).ok()?,
            },
            _ => return None,
        })
    };
    value.split(';').filter_map(one).collect()
}

/// The hold a drag on chart `slot`'s ⋯ takes, pressed at `press` with the
/// pointer now at `now`: none until the pointer has travelled
/// [`canvas::LIFT_PX`], so a slow click never moves the chart. A floating
/// chart is held where it floats; a docked one stays docked until the drop,
/// so a swap trades two places, and floats, if the drop floats it, at no
/// more than half the canvas each way, centred on the press. `None` for a
/// chart that cannot leave its place (the last docked one, or one in its
/// own window, or one folded to its strip).
#[must_use]
pub fn lifted(
    state: &CanvasState,
    area: CanvasRect,
    slot: Option<u32>,
    press: Option<(f32, f32)>,
    now: Option<(f32, f32)>,
) -> Option<FloatGesture> {
    let (slot, ((x, y), (to_x, to_y))) = slot.zip(press.zip(now))?;
    if (to_x - x).hypot(to_y - y) < canvas::LIFT_PX {
        return None;
    }
    let start = canvas::CanvasPoint::new(x, y);
    let held = |from| FloatGesture::Move { slot, from, start };
    if let Some(FloatHost::Canvas { rect }) = state.host(slot) {
        return Some(held(*rect));
    }
    if state.mode(slot) == Some(PaneMode::Minimized) {
        return None;
    }
    let stood = state
        .rects(area)
        .into_iter()
        .find(|(held, _)| *held == slot)?
        .1;
    let (min_w, min_h) = canvas::MIN_FLOAT_SIZE;
    let w = stood.w.min(area.w / 2.0).max(min_w);
    let size = CanvasRect::new(0.0, 0.0, w, stood.h.min(area.h / 2.0).max(min_h));
    let from = size.centred_in(CanvasRect::new(x, y, 0.0, 0.0));
    state.clone().float(slot, from).ok()?;
    Some(held(from))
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
    let start = canvas::CanvasPoint::new(rect.x + 10.0, rect.y + 10.0);
    let held = FloatGesture::Move {
        slot,
        from: *rect,
        start,
    };
    Some((held, (share(x)?, share(y)?)))
}
