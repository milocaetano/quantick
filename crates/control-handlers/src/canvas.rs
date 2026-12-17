//! The workspace canvas's capabilities over a headless host port.
//!
//! The handler parses and validates each call into one [`CanvasCommand`]; the host
//! applies it to the active tab's canvas (the model in
//! `quantick_workspace::canvas`) and answers the canvas as it stands after.
pub mod owner;
mod schema;

pub use schema::*;

use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec, dock_call};
use crate::lend::lent_host;
use quantick_control::{error::ControlError, registry::RegistryError};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::authority::{
    CANVAS_MODULE_ID, LAYOUT_PERMISSIONS, OBSERVE_PERMISSION_ID, Posture, READ, Spec, TRANSIENT,
};
use quantick_control_host::wire::canonical_f32;
use quantick_control_wire::workspace::{
    CanvasDimension, CanvasPaneDto, CanvasPaneKind, CanvasPaneMode, CanvasPlaceDto, CanvasSeamDto,
    CanvasView, LayoutPickerResult,
};
use quantick_operability::{Mapping, Source, UiBehaviour};
use quantick_workspace::canvas::{
    self, CanvasCommand, CanvasRect, CanvasRefusal, CanvasState, Corner, DockTarget, Drawn,
    DropTarget, Edge, FloatHost, PaneKind, PaneMenuItem, PaneMode, RemoveAnswer, SplitAxis,
    WidgetSpec,
};
use rust_decimal::{Decimal, prelude::ToPrimitive};
use serde::de::DeserializeOwned;
use serde_json::Value;

fn unavailable() -> ControlError {
    ControlError::invalid_request("the workspace canvas is unavailable")
}

lent_host! {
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

        /// Apply `command` to the active tab's canvas and answer the canvas after.
        fn act_on_canvas(&mut self, command: CanvasCommand) -> Result<CanvasResult, ControlError> {
            owner::answer(&mut *owner::lend(self)?, command)
        }
    }
    impl From;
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
        app.act_on_canvas(CanvasCommand::PickLayout { preset_id })
    }
}

/// The calls that take [`PaneInput`] alone, by index into [`ON_SLOT`].
pub struct OnSlot<const N: usize>;

/// The command a call on one slot takes.
type SlotAct = fn(u32) -> CanvasCommand;

/// Minimize, maximize, restore and return: each one's spec and act.
const ON_SLOT: [(CallSpec, SlotAct); 4] = [
    (
        canvas(
            MINIMIZE_CAPABILITY_ID,
            "Minimize a chart",
            "Folds a docked chart to a strip at its edge; the other charts take the space. Never asks. The last unfolded chart is refused.",
        ),
        |slot| CanvasCommand::Minimize { slot },
    ),
    (
        canvas(
            MAXIMIZE_CAPABILITY_ID,
            "Maximize a chart",
            "Fills the canvas with one docked chart until canvas.pane.restore, Esc or another maximize.",
        ),
        |slot| CanvasCommand::Maximize { slot },
    ),
    (
        canvas(
            RESTORE_CAPABILITY_ID,
            "Restore a chart",
            "Unfolds a minimized chart, or brings a maximized one back to its place.",
        ),
        |slot| CanvasCommand::Restore { slot },
    ),
    (
        canvas(
            RETURN_CAPABILITY_ID,
            "Return a chart to the canvas",
            "Brings a chart from its own window back over the canvas, floating and centred.",
        ),
        |slot| CanvasCommand::Return { slot },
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
        app.act_on_canvas(CanvasCommand::Remove { slot, confirm })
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
        app.act_on_canvas(CanvasCommand::AddWidget { widget_id })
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
        let rect = rect_of(rect)?;
        app.act_on_canvas(CanvasCommand::Float { slot, rect })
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
        app.act_on_canvas(CanvasCommand::Dock { slot, target })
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
        let corner = corner_of(corner);
        app.act_on_canvas(CanvasCommand::Park { slot, corner })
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
        let rect = rect_of(rect)?;
        if monitor
            .as_deref()
            .is_some_and(|name| name.trim().is_empty())
        {
            return Err(ControlError::invalid_request("monitor names no monitor"));
        }
        app.act_on_canvas(CanvasCommand::PopOut {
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
        let axis = axis_of(dimension);
        app.act_on_canvas(CanvasCommand::Resize { slot, axis, share })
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
        app.act_on_canvas(CanvasCommand::SeamDrag {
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
fn rect_of(rect: Option<CanvasRectDto>) -> Result<Option<CanvasRect>, ControlError> {
    let Some(CanvasRectDto { x, y, w, h }) = rect else {
        return Ok(None);
    };
    if [x, y, w, h].iter().all(|v| v.is_finite()) && w > 0.0 && h > 0.0 {
        Ok(Some(CanvasRect::new(x, y, w, h)))
    } else {
        Err(ControlError::invalid_request(
            "rect needs finite coordinates and a positive width and height",
        ))
    }
}

pub(crate) fn refused(refusal: CanvasRefusal) -> ControlError {
    let mut error = ControlError::invalid_request(refusal.to_string());
    if matches!(refusal, CanvasRefusal::SurfaceOnly(_)) {
        return error;
    }
    error.context.details = Some(serde_json::json!({ "refusal": refusal.code() }));
    if refusal == CanvasRefusal::ColumnHeights {
        error.context.next_steps = vec![
            "Move the boundary between stacked charts with layout.pane.resize_pair.".to_owned(),
        ];
    }
    error
}

const fn corner_of(corner: CanvasCorner) -> Corner {
    match corner {
        CanvasCorner::TopLeft => Corner::TopLeft,
        CanvasCorner::TopRight => Corner::TopRight,
        CanvasCorner::BottomLeft => Corner::BottomLeft,
        CanvasCorner::BottomRight => Corner::BottomRight,
    }
}

const fn axis_of(dimension: CanvasDimension) -> SplitAxis {
    match dimension {
        CanvasDimension::Width => SplitAxis::Row,
        CanvasDimension::Height => SplitAxis::Column,
    }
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

/// The capability that does what a drop on `target` does.
#[must_use]
pub const fn target_capability(target: DropTarget) -> &'static str {
    match target {
        DropTarget::Park(_) => PARK_CAPABILITY_ID,
        DropTarget::Dock(_) | DropTarget::Float => DOCK_CAPABILITY_ID,
    }
}

/// The add menu's capability, and the command its row `widget` takes.
#[must_use]
pub fn add_act(widget: &WidgetSpec) -> (&'static str, CanvasCommand) {
    let widget_id = widget.id.to_owned();
    (
        ADD_WIDGET_CAPABILITY_ID,
        CanvasCommand::AddWidget { widget_id },
    )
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

/// A `QUANTICK_CANVAS_ACTS` value: canvas commands split by `;`, each
/// `add:<widget>`, `float:<slot>`, `dock:<slot>:<edge>`,
/// `dock:<slot>:beside:<slot>:<side>`, `dock:<slot>:swap:<slot>`,
/// `park:<slot>:<corner>`, `pop_out:<slot>`, `return:<slot>`,
/// `minimize:<slot>`, `maximize:<slot>`, `restore:<slot>`, `remove:<slot>`
/// or `resize:<slot>:<dimension>:<share>`, edges, corners and dimensions
/// as the wire names them. A command that does not parse is left out.
#[must_use]
pub fn hook_acts(value: &str) -> Vec<CanvasCommand> {
    fn named<T: DeserializeOwned>(word: &str) -> Option<T> {
        serde_json::from_value(Value::String(word.trim().to_owned())).ok()
    }
    let one = |act: &str| -> Option<CanvasCommand> {
        let mut words = act.trim().split(':');
        let verb = words.next()?;
        if verb == "add" {
            let widget_id = words.next()?.trim().to_owned();
            return Some(CanvasCommand::AddWidget { widget_id });
        }
        let slot: u32 = words.next()?.trim().parse().ok()?;
        Some(match (verb, words.next()) {
            ("float", None) => CanvasCommand::Float { slot, rect: None },
            ("dock", Some(place)) => CanvasCommand::Dock {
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
            ("park", Some(corner)) => CanvasCommand::Park {
                slot,
                corner: corner_of(named(corner)?),
            },
            ("pop_out", None) => CanvasCommand::PopOut {
                slot,
                monitor: None,
                rect: None,
            },
            ("return", None) => CanvasCommand::Return { slot },
            ("minimize", None) => CanvasCommand::Minimize { slot },
            ("maximize", None) => CanvasCommand::Maximize { slot },
            ("restore", None) => CanvasCommand::Restore { slot },
            ("remove", None) => CanvasCommand::Remove {
                slot,
                confirm: true,
            },
            ("resize", Some(dimension)) => CanvasCommand::Resize {
                slot,
                axis: axis_of(named(dimension)?),
                share: share_of(words.next()?.trim()).ok()?,
            },
            _ => return None,
        })
    };
    value.split(';').filter_map(one).collect()
}

/// What a drag on a floating chart's grip is keyed by.
const GRIP: &str = "the grip of a floating chart or the ⋯ of a docked one, a drag whose drop the canvas model's `drop_target` decides";

/// UI behaviours this module performs; joined into the matrix by the manifest's `ui: BEHAVIOURS`.
pub const BEHAVIOURS: &[UiBehaviour] = &[
    UiBehaviour {
        id: "canvas.window_menu.open",
        title: "Open the window menu from the toolbar's list door",
        reach: "the toolbar's list door at its left end",
        keys: &[(Source::ToolbarAction, "ToggleWindowMenu")],
        mapping: Mapping::Capabilities(&["canvas.window_menu.open"]),
    },
    UiBehaviour {
        id: "canvas.pane.minimize",
        title: "Fold a chart to a strip at its edge",
        reach: "a chart header's ⋯ menu, Minimize; the remove dialog's Minimize instead",
        keys: &[(
            Source::Authored,
            "a row of the chart's ⋯ menu, whose rows are `PaneMenuItem`, not an action enum",
        )],
        mapping: Mapping::Capabilities(&["canvas.pane.minimize"]),
    },
    UiBehaviour {
        id: "canvas.pane.maximize",
        title: "Fill the canvas with one chart",
        reach: "a chart header's ⋯ menu, Maximize",
        keys: &[(
            Source::Authored,
            "a row of the chart's ⋯ menu, whose rows are `PaneMenuItem`, not an action enum",
        )],
        mapping: Mapping::Capabilities(&["canvas.pane.maximize"]),
    },
    UiBehaviour {
        id: "canvas.pane.restore",
        title: "Bring a folded or maximized chart back to its place",
        reach: "a folded chart's » restore, the ⋯ menu's Restore size, Esc while a chart fills the canvas",
        keys: &[(
            Source::Authored,
            "a row of the chart's ⋯ menu, whose rows are `PaneMenuItem`, not an action enum",
        )],
        mapping: Mapping::Capabilities(&["canvas.pane.restore"]),
    },
    UiBehaviour {
        id: "canvas.pane.remove",
        title: "Remove a chart from the canvas, asking first when the save holds it",
        reach: "a chart header's ⋯ menu, Remove chart, then the dialog's Remove",
        keys: &[(
            Source::Authored,
            "a row of the chart's ⋯ menu, whose rows are `PaneMenuItem`, not an action enum",
        )],
        mapping: Mapping::Capabilities(&["canvas.pane.remove"]),
    },
    UiBehaviour {
        id: "canvas.widget.add",
        title: "Add a chart or a widget to the canvas",
        reach: "the toolbar's + left of the capsule, then a row of ADD TO CANVAS",
        keys: &[(Source::ToolbarAction, "ToggleAddMenu")],
        mapping: Mapping::Capabilities(&["canvas.widget.add"]),
    },
    UiBehaviour {
        id: "canvas.pane.float",
        title: "Float a docked chart, or move or resize a floating one over the canvas",
        reach: "a chart's non-control title bar or ⋯ dragged; its ⋯ → Float; a floating chart's edge dragged to resize",
        keys: &[(Source::Authored, GRIP)],
        mapping: Mapping::Capabilities(&["canvas.pane.float"]),
    },
    UiBehaviour {
        id: "canvas.pane.dock",
        title: "Dock a floating chart into the layout at a canvas edge, beside a docked chart, or in a docked chart's place",
        reach: "drag a chart's title bar onto a canvas edge or a hovered pane's directional guide; Swap exchanges positions; the highlighted preview shows the result; also ⋯ → Dock left/right/top/bottom",
        keys: &[(Source::Authored, GRIP)],
        mapping: Mapping::Capabilities(&["canvas.pane.dock"]),
    },
    UiBehaviour {
        id: "canvas.pane.park",
        title: "Park a floating chart in a canvas corner",
        reach: "a chart's title bar dragged onto a canvas corner marked Park",
        keys: &[(Source::Authored, GRIP)],
        mapping: Mapping::Capabilities(&["canvas.pane.park"]),
    },
    UiBehaviour {
        id: "canvas.pane.pop_out",
        title: "Open a chart in its own OS window",
        reach: "a chart's ⋯ → Open in new window; a title-bar drag past the window edge; drag a pop-out title bar to reposition it",
        keys: &[(
            Source::Authored,
            "a row of the chart's ⋯ menu, whose rows are `PaneMenuItem`, not an action enum",
        )],
        mapping: Mapping::Capabilities(&["canvas.pane.pop_out"]),
    },
    UiBehaviour {
        id: "canvas.pane.return",
        title: "Bring a chart from its own window back over the canvas",
        reach: "the chart window's ⋯ menu, Return to canvas; closing that window",
        keys: &[(
            Source::Authored,
            "a row of the chart's ⋯ menu, whose rows are `PaneMenuItem`, not an action enum",
        )],
        mapping: Mapping::Capabilities(&["canvas.pane.return"]),
    },
    UiBehaviour {
        id: "canvas.pane.resize",
        title: "Resize docked charts of a canvas layout",
        reach: "drag the divider between two docked charts of a layout the canvas tree lays out",
        keys: &[(
            Source::Authored,
            "a drag on a seam the canvas model's `tree_seams` lists",
        )],
        mapping: Mapping::Capabilities(&["canvas.pane.resize"]),
    },
    UiBehaviour {
        id: "canvas.seam.drag",
        title: "Fold a docked chart to its rail, or reopen it, by its seam",
        reach: "drag a seam of a layout the canvas tree lays out to the canvas edge, or a rail back",
        keys: &[(
            Source::Authored,
            "a drag on a seam or rail, as workspace.summary lists each tab's canvas.seams",
        )],
        mapping: Mapping::Capabilities(&["canvas.seam.drag"]),
    },
];
