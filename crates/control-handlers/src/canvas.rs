//! The workspace canvas's capabilities over a headless host port.
//!
//! The handler parses and validates each call into one [`CanvasCommand`]; the host
//! applies it to the active tab's canvas (the model in
//! `quantick_workspace::canvas`) and answers the canvas as it stands after.
pub mod owner;

use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec, dock_call};
use crate::lend::{Family, Lend};
use quantick_control::wire::{canonical_decimal, canonical_f32};
use quantick_control::{error::ControlError, registry::RegistryError};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::authority::Spec;
use quantick_control_wire::canvas::{
    ADD_WIDGET, AddWidgetInput, CanvasCorner, CanvasEdge, CanvasRectDto, CanvasResult, DOCK,
    DockPaneInput, FLOAT, FloatPaneInput, LAYOUT_PICKER, LayoutPickerInput, MAX_SEAM_TRAVEL_PT,
    MAXIMIZE, MINIMIZE, OPEN_WINDOW_MENU, PARK, PICK_LAYOUT, POP_OUT, PaneInput, ParkPaneInput,
    PickLayoutInput, PopOutInput, REMOVE, RESIZE, RESTORE, RETURN, RemovePaneInput,
    ResizePaneInput, SEAM_DRAG, SHARE_DECIMAL_PLACES, SeamDragInput, WindowMenuInput,
    WindowMenuResult,
};
use quantick_control_wire::command::{CommandId, Invoke};
use quantick_control_wire::workspace::{
    CanvasDimension, CanvasPaneDto, CanvasPaneKind, CanvasPaneMode, CanvasPlaceDto, CanvasSeamDto,
    CanvasView, LayoutPickerResult,
};
use quantick_operability::{Mapping, Source, UiBehaviour};
use quantick_workspace::canvas::{
    self, CanvasCommand, CanvasRect, CanvasRefusal, CanvasState, Corner, DockTarget, Drawn, Edge,
    FloatHost, PaneKind, PaneMode, SplitAxis,
};
use rust_decimal::{Decimal, prelude::ToPrimitive};
use serde::de::DeserializeOwned;
use serde_json::Value;

fn unavailable() -> ControlError {
    ControlError::invalid_request("the workspace canvas is unavailable")
}

/// The canvas family: every call borrows the owner of the active tab's
/// canvas, when the window has one.
pub struct Canvas;

impl Family for Canvas {
    type Lent<'a> = Option<Box<dyn owner::CanvasOwner + 'a>>;
}

/// Open the window menu at the toolbar's list door; answers whether it is up.
///
/// # Errors
/// The window has no canvas.
pub fn open_window_menu<H: Lend<Canvas> + ?Sized>(host: &mut H) -> Result<bool, ControlError> {
    Ok(owner::lend(host)?.open_window_menu())
}

/// The active tab's layout picker, as the toolbar draws it.
///
/// # Errors
/// The window has no canvas.
pub fn layout_picker<H: Lend<Canvas> + ?Sized>(
    host: &mut H,
) -> Result<LayoutPickerResult, ControlError> {
    Ok(owner::lend(host)?.picker_read())
}

/// Apply `command` to the active tab's canvas and answer the canvas after.
///
/// # Errors
/// The window has no canvas, or the canvas refuses the command.
pub fn act_on_canvas<H: Lend<Canvas> + ?Sized>(
    host: &mut H,
    command: CanvasCommand,
) -> Result<CanvasResult, ControlError> {
    owner::answer(&mut *owner::lend(host)?, command)
}

/// The call that runs `command` as the trader's hand. Placing a chart (float,
/// dock, park, pop out) and sizing one leave no row in a replay's trace when
/// the hand makes the call. A dragged chart sends one act, when the drag ends.
#[must_use]
pub fn by_hand(command: CanvasCommand) -> Invoke {
    let on_slot = |spec: Spec, slot| Invoke::new(CommandId::new(spec.id), &PaneInput { slot });
    let rect_dto = |CanvasRect { x, y, w, h }| CanvasRectDto { x, y, w, h };
    // The model holds both finite; a value that is not moves nothing.
    let decimal = |value| {
        canonical_f32(value, SHARE_DECIMAL_PLACES)
            .unwrap_or_else(|| canonical_decimal(Decimal::ZERO))
    };
    match command {
        CanvasCommand::PickLayout { preset_id } => Invoke::new(
            CommandId::new(PICK_LAYOUT.id),
            &PickLayoutInput { preset_id },
        ),
        CanvasCommand::Minimize { slot } => on_slot(MINIMIZE, slot),
        CanvasCommand::Maximize { slot } => on_slot(MAXIMIZE, slot),
        CanvasCommand::Restore { slot } => on_slot(RESTORE, slot),
        CanvasCommand::Return { slot } => on_slot(RETURN, slot),
        CanvasCommand::Remove { slot, confirm } => Invoke::new(
            CommandId::new(REMOVE.id),
            &RemovePaneInput { slot, confirm },
        ),
        CanvasCommand::AddWidget { widget_id } => {
            Invoke::new(CommandId::new(ADD_WIDGET.id), &AddWidgetInput { widget_id })
        }
        CanvasCommand::Float { slot, rect } => {
            let rect = rect.map(rect_dto);
            Invoke::new(CommandId::new(FLOAT.id), &FloatPaneInput { slot, rect })
        }
        CanvasCommand::Dock { slot, target } => {
            let mut input = DockPaneInput {
                slot,
                edge: None,
                beside: None,
                side: None,
                swap_with: None,
            };
            match target {
                DockTarget::Canvas(edge) => input.edge = Some(edge_dto(edge)),
                DockTarget::Beside { slot, side } => {
                    (input.beside, input.side) = (Some(slot), Some(edge_dto(side)));
                }
                DockTarget::Swap(slot) => input.swap_with = Some(slot),
            }
            Invoke::new(CommandId::new(DOCK.id), &input)
        }
        CanvasCommand::Park { slot, corner } => {
            let corner = match corner {
                Corner::TopLeft => CanvasCorner::TopLeft,
                Corner::TopRight => CanvasCorner::TopRight,
                Corner::BottomLeft => CanvasCorner::BottomLeft,
                Corner::BottomRight => CanvasCorner::BottomRight,
            };
            Invoke::new(CommandId::new(PARK.id), &ParkPaneInput { slot, corner })
        }
        CanvasCommand::PopOut {
            slot,
            monitor,
            rect,
        } => {
            let input = PopOutInput {
                slot,
                monitor,
                rect: rect.map(rect_dto),
            };
            Invoke::new(CommandId::new(POP_OUT.id), &input)
        }
        CanvasCommand::Resize { slot, axis, share } => {
            let input = ResizePaneInput {
                slot,
                dimension: dimension_of(axis),
                share: decimal(share),
            };
            Invoke::new(CommandId::new(RESIZE.id), &input)
        }
        CanvasCommand::SeamDrag {
            path,
            index,
            travel,
        } => {
            let input = SeamDragInput {
                path,
                index,
                travel: decimal(travel),
            };
            Invoke::new(CommandId::new(SEAM_DRAG.id), &input)
        }
    }
}

/// Dock every canvas capability. The window menu is presentation and never
/// enters a replay's trace; the canvas edits are traced like layout edits, save
/// that the hand's placing and sizing of a chart is not.
pub fn register<H: Lend<Canvas> + ?Sized, A: JournalAccess>(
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

impl<H: Lend<Canvas> + ?Sized> Call<H> for WindowMenuInput {
    type Input = Self;
    type Answer = WindowMenuResult;
    const SPEC: CallSpec = CallSpec::untraced(OPEN_WINDOW_MENU);

    fn run<A: JournalAccess>(
        _: Self,
        app: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<WindowMenuResult, ControlError> {
        let open = open_window_menu(app)?;
        Ok(WindowMenuResult { open })
    }
}

impl<H: Lend<Canvas> + ?Sized> Call<H> for LayoutPickerInput {
    type Input = Self;
    type Answer = LayoutPickerResult;
    const SPEC: CallSpec = CallSpec::untraced(LAYOUT_PICKER);

    fn run<A: JournalAccess>(
        _: Self,
        app: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<LayoutPickerResult, ControlError> {
        layout_picker(app)
    }
}

impl<H: Lend<Canvas> + ?Sized> Call<H> for PickLayoutInput {
    type Input = Self;
    type Answer = CanvasResult;
    const SPEC: CallSpec = CallSpec::traced(PICK_LAYOUT);

    fn run<A: JournalAccess>(
        input: Self,
        app: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<CanvasResult, ControlError> {
        let preset_id = input.preset_id;
        act_on_canvas(app, CanvasCommand::PickLayout { preset_id })
    }
}

/// The calls that take [`PaneInput`] alone, by index into [`ON_SLOT`].
pub struct OnSlot<const N: usize>;

/// The command a call on one slot takes.
type SlotAct = fn(u32) -> CanvasCommand;

/// Minimize, maximize, restore and return: each one's spec and act.
const ON_SLOT: [(Spec, SlotAct); 4] = [
    (MINIMIZE, |slot| CanvasCommand::Minimize { slot }),
    (MAXIMIZE, |slot| CanvasCommand::Maximize { slot }),
    (RESTORE, |slot| CanvasCommand::Restore { slot }),
    (RETURN, |slot| CanvasCommand::Return { slot }),
];

impl<H: Lend<Canvas> + ?Sized, const N: usize> Call<H> for OnSlot<N> {
    type Input = PaneInput;
    type Answer = CanvasResult;
    const SPEC: CallSpec = CallSpec::traced(ON_SLOT[N].0);

    fn run<A: JournalAccess>(
        input: PaneInput,
        app: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<CanvasResult, ControlError> {
        act_on_canvas(app, ON_SLOT[N].1(input.slot))
    }
}

impl<H: Lend<Canvas> + ?Sized> Call<H> for RemovePaneInput {
    type Input = Self;
    type Answer = CanvasResult;
    const SPEC: CallSpec = CallSpec::traced(REMOVE);

    fn run<A: JournalAccess>(
        input: Self,
        app: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<CanvasResult, ControlError> {
        let RemovePaneInput { slot, confirm } = input;
        act_on_canvas(app, CanvasCommand::Remove { slot, confirm })
    }
}

impl<H: Lend<Canvas> + ?Sized> Call<H> for AddWidgetInput {
    type Input = Self;
    type Answer = CanvasResult;
    const SPEC: CallSpec = CallSpec::traced(ADD_WIDGET);

    fn run<A: JournalAccess>(
        input: Self,
        app: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<CanvasResult, ControlError> {
        let AddWidgetInput { widget_id } = input;
        act_on_canvas(app, CanvasCommand::AddWidget { widget_id })
    }
}

impl<H: Lend<Canvas> + ?Sized> Call<H> for FloatPaneInput {
    type Input = Self;
    type Answer = CanvasResult;
    const SPEC: CallSpec = CallSpec::traced(FLOAT).untraced_by_hand();

    fn run<A: JournalAccess>(
        input: Self,
        app: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<CanvasResult, ControlError> {
        let FloatPaneInput { slot, rect } = input;
        let rect = rect_of(rect)?;
        act_on_canvas(app, CanvasCommand::Float { slot, rect })
    }
}

impl<H: Lend<Canvas> + ?Sized> Call<H> for DockPaneInput {
    type Input = Self;
    type Answer = CanvasResult;
    const SPEC: CallSpec = CallSpec::traced(DOCK).untraced_by_hand();

    fn run<A: JournalAccess>(
        input: Self,
        app: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<CanvasResult, ControlError> {
        let target = dock_target(&input)?;
        let slot = input.slot;
        act_on_canvas(app, CanvasCommand::Dock { slot, target })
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

const fn edge_dto(edge: Edge) -> CanvasEdge {
    match edge {
        Edge::Left => CanvasEdge::Left,
        Edge::Right => CanvasEdge::Right,
        Edge::Top => CanvasEdge::Top,
        Edge::Bottom => CanvasEdge::Bottom,
    }
}

impl<H: Lend<Canvas> + ?Sized> Call<H> for ParkPaneInput {
    type Input = Self;
    type Answer = CanvasResult;
    const SPEC: CallSpec = CallSpec::traced(PARK).untraced_by_hand();

    fn run<A: JournalAccess>(
        input: Self,
        app: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<CanvasResult, ControlError> {
        let ParkPaneInput { slot, corner } = input;
        let corner = corner_of(corner);
        act_on_canvas(app, CanvasCommand::Park { slot, corner })
    }
}

impl<H: Lend<Canvas> + ?Sized> Call<H> for PopOutInput {
    type Input = Self;
    type Answer = CanvasResult;
    const SPEC: CallSpec = CallSpec::traced(POP_OUT).untraced_by_hand();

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
        act_on_canvas(
            app,
            CanvasCommand::PopOut {
                slot,
                monitor,
                rect,
            },
        )
    }
}

impl<H: Lend<Canvas> + ?Sized> Call<H> for ResizePaneInput {
    type Input = Self;
    type Answer = CanvasResult;
    const SPEC: CallSpec = CallSpec::traced(RESIZE).untraced_by_hand();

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
        act_on_canvas(app, CanvasCommand::Resize { slot, axis, share })
    }
}

impl<H: Lend<Canvas> + ?Sized> Call<H> for SeamDragInput {
    type Input = Self;
    type Answer = CanvasResult;
    const SPEC: CallSpec = CallSpec::traced(SEAM_DRAG).untraced_by_hand();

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
        act_on_canvas(
            app,
            CanvasCommand::SeamDrag {
                path,
                index,
                travel,
            },
        )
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

const fn dimension_of(axis: SplitAxis) -> CanvasDimension {
    match axis {
        SplitAxis::Row => CanvasDimension::Width,
        SplitAxis::Column => CanvasDimension::Height,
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
        dimension: dimension_of(seam.axis),
        resizable: seam.resizable,
        rail_slot: seam.rail,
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
