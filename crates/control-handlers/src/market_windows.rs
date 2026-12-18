//! Market-tab presentation and native-window inspection, validated here and
//! carried out through one host port. Runtime ownership stays in workspace.
use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec, dock_call};
use quantick_control::{
    error::ControlError,
    registry::{IdempotencyPolicy, RegistryError},
    wire::WireU64,
};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::authority::{
    LAYOUT_MODULE_ID, LAYOUT_PERMISSIONS, Posture, Spec, TRANSIENT,
};
use quantick_control_host::projection::ProjectionRegistry;
use quantick_control_wire::native_window::{WindowInput, WindowState};
use quantick_control_wire::readback::{Readback, snapshot};
use quantick_control_wire::workspace::{
    MarketWindowSnapshot, NativeObservation, PhysicalPlacement,
};
use quantick_operability::{Mapping, Source, UiBehaviour};
use quantick_workspace::arrangement::{
    Arrangement, TabId, TabRuntime,
    tab_drag::Gesture,
    window_commands::{WindowCommand, WindowCommandError, WindowCommandResult},
    windows::{TabWindows, WindowError, WindowId},
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// What the window lends the market-window and native-window calls.
pub trait NativeWindowHost {
    /// Resolve once before a read can park; later focus changes cannot retarget it.
    fn pin_capture_window(
        &self,
        requested: Option<quantick_control::wire::WireU64>,
    ) -> Result<quantick_control::wire::WireU64, ControlError> {
        let id = requested.unwrap_or(quantick_control::wire::WireU64::new(0));
        if id.get() != 0 {
            return Err(ControlError::invalid_request(
                "market_window.missing_window",
            ));
        }
        Ok(id)
    }
    /// Switch only the read presentation, returning the previous presentation.
    fn present_capture_window(
        &mut self,
        window: quantick_control::wire::WireU64,
    ) -> Result<quantick_control::wire::WireU64, ControlError> {
        self.pin_capture_window(Some(window))
    }
    fn capture_scene(&self) -> Option<&quantick_control_wire::scene::SceneSnapshot> {
        None
    }
    fn set_capture_scene(&mut self, _: Option<quantick_control_wire::scene::SceneSnapshot>) {}

    fn request_targeted_native_window(
        &mut self,
        input: WindowInput,
    ) -> Result<quantick_control::wire::WireU64, ControlError> {
        if input.window_id.is_some_and(|id| id.get() != 0) {
            return Err(ControlError::invalid_request(
                "market_window.missing_window",
            ));
        }
        self.request_native_window(input.state)?;
        Ok(quantick_control::wire::WireU64::new(0))
    }
    fn market_windows(&self) -> WindowsSnapshot {
        WindowsSnapshot::default()
    }
    fn operate_market_tabs(&mut self, _: TabOperation) -> Result<TabOperationResult, ControlError> {
        Err(ControlError::invalid_request(
            "market windows are unavailable",
        ))
    }
    fn place_native_window(&mut self, _: PlacementInput) -> Result<PlacementResult, ControlError> {
        Err(ControlError::invalid_request(
            "native window placement is unavailable",
        ))
    }
    fn request_native_window(&mut self, _: WindowState) -> Result<(), ControlError> {
        Err(ControlError::invalid_request(
            "native window is unavailable",
        ))
    }
}

pub fn register_scope<H: NativeWindowHost + ?Sized + 'static>(
    registry: &mut ProjectionRegistry<H>,
) -> Result<(), quantick_control_host::projection::ProjectionRegistryError> {
    registry.register_scope(
        crate::ids::registry_id(quantick_control::id::SnapshotScopeId::new(WINDOWS_SCOPE_ID))?,
        crate::ids::registry_id(quantick_control::id::ModuleId::new(quantick_control_wire::workspace::MODULE_ID))?,
        1, "Market windows",
        "Bounded windows, stable IDs, ordered tabs, independent selections, staged gesture state and observed native geometry. Join tab IDs with workspace.summary, chart.summary, health.summary and session.replay for runtime and processing continuity. Observations are independent of accepted requests.",
        &["observe", "observe.workspace"], project,
    )
}
fn project<H: NativeWindowHost + ?Sized>(
    host: &H,
    _: quantick_control_host::projection::CaptureContext,
) -> WindowsSnapshot {
    host.market_windows()
}

pub const WINDOWS_SCOPE_ID: &str = "workspace.windows";
pub const REORDER_CAPABILITY_ID: &str = "layout.market_tab.reorder";
pub const DETACH_CAPABILITY_ID: &str = "layout.market_tab.detach";
pub const ATTACH_CAPABILITY_ID: &str = "layout.market_tab.attach";
pub const SELECT_CAPABILITY_ID: &str = "layout.market_tab.select";
pub const BEGIN_DRAG_CAPABILITY_ID: &str = "layout.market_tab.drag.begin";
pub const CANCEL_DRAG_CAPABILITY_ID: &str = "layout.market_tab.drag.cancel";
pub const CLOSE_WINDOW_CAPABILITY_ID: &str = "layout.window.close";
pub const PLACE_WINDOW_CAPABILITY_ID: &str = "layout.window.placement.set";
pub const MAX_WINDOWS: usize = 256;
pub const MAX_TABS_PER_WINDOW: usize = 1024;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TabInput {
    pub tab_id: WireU64,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReorderInput {
    pub tab_id: WireU64,
    pub position: WireU64,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AttachInput {
    pub tab_id: WireU64,
    pub window_id: WireU64,
    pub position: WireU64,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SelectInput {
    pub tab_id: WireU64,
    pub window_id: WireU64,
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WindowTarget {
    /// Omitted means the focused live market window, never a hidden root shell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_id: Option<WireU64>,
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CancelInput {}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlacementInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_id: Option<WireU64>,
    pub placement: PhysicalPlacement,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
pub struct PlacementResult {
    pub window_id: WireU64,
    /// Accepted for a native frame. The OS may clamp size or placement; inspect workspace.windows.
    pub requested: PhysicalPlacement,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DragSnapshot {
    pub pending: bool,
    /// True after cancellation until another drag begins or completes.
    pub cancelled: bool,
    pub tab_id: Option<WireU64>,
    pub source_window_id: Option<WireU64>,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WindowsSnapshot {
    /// Windows uses an exposed same-process native target. Other platforms preserve
    /// same-window reorder/detach and cancel ambiguous cross-window pointer drops.
    pub native_drop_targeting: String,
    pub focused_window_id: Option<WireU64>,
    pub presented_window_id: Option<WireU64>,
    #[schemars(length(max = 256))]
    pub windows: Vec<MarketWindowSnapshot>,
    pub omitted_windows: WireU64,
    pub drag: DragSnapshot,
}
impl Default for WindowsSnapshot {
    fn default() -> Self {
        Self {
            native_drop_targeting: "unavailable".to_owned(),
            focused_window_id: None,
            presented_window_id: None,
            windows: Vec::new(),
            omitted_windows: WireU64::new(0),
            drag: DragSnapshot::default(),
        }
    }
}
impl WindowsSnapshot {
    pub fn tab_location(&self, tab: WireU64) -> (Option<WireU64>, Option<WireU64>, bool) {
        self.windows
            .iter()
            .find_map(|window| {
                window
                    .ordered_tab_ids
                    .iter()
                    .position(|id| *id == tab)
                    .map(|index| {
                        (
                            Some(window.window_id),
                            Some(WireU64::new(index as u64)),
                            window.selected_tab_id == tab,
                        )
                    })
            })
            .unwrap_or((None, None, false))
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct TabOperationResult {
    pub changed: bool,
    pub tab_id: Option<WireU64>,
    pub source_window_id: Option<WireU64>,
    pub window_id: Option<WireU64>,
    pub position: Option<WireU64>,
    pub drag: DragSnapshot,
}

/// Validated handler request; workspace alone decides ownership and insertion policy.
pub enum TabOperation {
    Reorder(ReorderInput),
    Detach(TabInput),
    Attach(AttachInput),
    Select(SelectInput),
    BeginDrag(TabInput),
    CancelDrag,
    Close(WindowTarget),
}

/// A native window act: keyed, since repeating one would act twice.
const KEYED: Posture = Posture {
    idempotency: IdempotencyPolicy::Required,
    cost: 2048,
    ..TRANSIENT
};

/// A tab or window operation, answered with [`TabOperationResult`].
#[must_use]
const fn operation(id: &'static str, title: &'static str, description: &'static str) -> CallSpec {
    CallSpec::untraced(Spec {
        id,
        module: LAYOUT_MODULE_ID,
        title,
        description,
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: Some(
            "A required idempotency key replays the original structured result without repeating the operation. Invalid or stale targets change nothing. Inspect workspace.windows for the current presentation; native effects are asynchronous.",
        ),
        posture: KEYED,
        pagination: None,
    })
}

pub fn register<H: NativeWindowHost + ?Sized, A: JournalAccess>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    dock_call::<ReorderInput, _, _>(registry)?;
    dock_call::<OnTab<false>, _, _>(registry)?;
    dock_call::<AttachInput, _, _>(registry)?;
    dock_call::<SelectInput, _, _>(registry)?;
    dock_call::<OnTab<true>, _, _>(registry)?;
    dock_call::<CancelInput, _, _>(registry)?;
    dock_call::<WindowTarget, _, _>(registry)?;
    dock_call::<PlacementInput, _, _>(registry)
}

impl<H: NativeWindowHost + ?Sized> Call<H> for ReorderInput {
    type Input = Self;
    type Answer = TabOperationResult;
    const SPEC: CallSpec = operation(
        REORDER_CAPABILITY_ID,
        "Reorder a market tab",
        "Moves the same tab within its window. Position is the insertion index after excluding that tab; ownership, feeds and workers are preserved.",
    );

    fn run<A: JournalAccess>(
        input: Self,
        app: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<TabOperationResult, ControlError> {
        app.operate_market_tabs(TabOperation::Reorder(input))
    }
}

/// The two calls on [`TabInput`] alone: detach, or (`BEGIN`) stage a drag.
pub struct OnTab<const BEGIN: bool>;

impl<H: NativeWindowHost + ?Sized, const BEGIN: bool> Call<H> for OnTab<BEGIN> {
    type Input = TabInput;
    type Answer = TabOperationResult;
    const SPEC: CallSpec = if BEGIN {
        operation(
            BEGIN_DRAG_CAPABILITY_ID,
            "Stage a market-tab drag",
            "Stages the same ownership token a native drag uses, without changing ownership or order. Refused while another gesture is pending. Complete through a transfer operation or cancel explicitly.",
        )
    } else {
        operation(
            DETACH_CAPABILITY_ID,
            "Detach a market tab",
            "Transfers the same tab into a new native window. The last tab can detach, retiring its empty source window while sibling windows survive.",
        )
    };

    fn run<A: JournalAccess>(
        input: TabInput,
        app: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<TabOperationResult, ControlError> {
        let operation = if BEGIN {
            TabOperation::BeginDrag(input)
        } else {
            TabOperation::Detach(input)
        };
        app.operate_market_tabs(operation)
    }
}

impl<H: NativeWindowHost + ?Sized> Call<H> for AttachInput {
    type Input = Self;
    type Answer = TabOperationResult;
    const SPEC: CallSpec = operation(
        ATTACH_CAPABILITY_ID,
        "Attach a market tab",
        "Transfers the same tab to the named live window at an insertion index after excluding that tab. Empty source windows retire without closing their runtime.",
    );

    fn run<A: JournalAccess>(
        input: Self,
        app: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<TabOperationResult, ControlError> {
        app.operate_market_tabs(TabOperation::Attach(input))
    }
}

impl<H: NativeWindowHost + ?Sized> Call<H> for SelectInput {
    type Input = Self;
    type Answer = TabOperationResult;
    const SPEC: CallSpec = operation(
        SELECT_CAPABILITY_ID,
        "Select a market tab in one window",
        "Selects a tab owned by the named window without changing another window's selection or native keyboard focus.",
    );

    fn run<A: JournalAccess>(
        input: Self,
        app: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<TabOperationResult, ControlError> {
        app.operate_market_tabs(TabOperation::Select(input))
    }
}

impl<H: NativeWindowHost + ?Sized> Call<H> for CancelInput {
    type Input = Self;
    type Answer = TabOperationResult;
    const SPEC: CallSpec = operation(
        CANCEL_DRAG_CAPABILITY_ID,
        "Cancel the staged market-tab drag",
        "Cancels the pending native or agent tab gesture, preserving every window's ownership and tab order. Inspection reports pending and cancelled state.",
    );

    fn run<A: JournalAccess>(
        _: Self,
        app: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<TabOperationResult, ControlError> {
        app.operate_market_tabs(TabOperation::CancelDrag)
    }
}

impl<H: NativeWindowHost + ?Sized> Call<H> for WindowTarget {
    type Input = Self;
    type Answer = TabOperationResult;
    const SPEC: CallSpec = operation(
        CLOSE_WINDOW_CAPABILITY_ID,
        "Close a market window and preserve its tabs",
        "Retires a live native market window and appends its tabs to a surviving window without recreating sessions. The final market window is refused: process exit is outside agent authority.",
    );

    fn run<A: JournalAccess>(
        input: Self,
        app: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<TabOperationResult, ControlError> {
        app.operate_market_tabs(TabOperation::Close(input))
    }
}

impl<H: NativeWindowHost + ?Sized> Call<H> for PlacementInput {
    type Input = Self;
    type Answer = PlacementResult;
    const SPEC: CallSpec = CallSpec::untraced(Spec {
        id: PLACE_WINDOW_CAPABILITY_ID,
        module: LAYOUT_MODULE_ID,
        title: "Place a native market window",
        description: "Requests outer origin and inner size in physical desktop pixels for the named window, or the focused window when omitted. Coordinates may be negative. The OS can clamp the requested rectangle; workspace.windows reports the actual native viewport separately. No market, feed or worker is recreated.",
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: Some(
            "A required key replays the accepted placement without issuing it again.",
        ),
        posture: Posture {
            cost: 1024,
            ..KEYED
        },
        pagination: None,
    });

    fn run<A: JournalAccess>(
        input: Self,
        app: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<PlacementResult, ControlError> {
        input.placement.validate()?;
        app.place_native_window(input)
    }
}

/// The `market_window.*` code a refused window command answers with.
pub fn command_error(error: WindowCommandError) -> ControlError {
    ControlError::invalid_request(match error {
        WindowCommandError::Window(WindowError::MissingTab) => "market_window.missing_tab",
        WindowCommandError::Window(WindowError::MissingWindow) => "market_window.missing_window",
        WindowCommandError::Window(WindowError::InvalidPosition) => {
            "market_window.invalid_position"
        }
        WindowCommandError::Window(WindowError::StaleDrag) => "market_window.stale_drag",
        WindowCommandError::Window(WindowError::IdentityExhausted) => {
            "market_window.identity_exhausted"
        }
        WindowCommandError::DragPending => "market_window.drag_pending",
        WindowCommandError::OtherDragPending => "market_window.other_drag_pending",
        WindowCommandError::TabNotOwned => "market_window.tab_not_owned_by_window",
        WindowCommandError::FinalWindow => "market_window.final_window_exit_forbidden",
    })
}

/// The named live window, or the focused one when omitted.
pub fn target_window(windows: &TabWindows, id: Option<WireU64>) -> Result<WindowId, ControlError> {
    let id = id.map_or(windows.focused(), |id| WindowId(id.get()));
    windows
        .window(id)
        .ok_or_else(|| command_error(WindowError::MissingWindow.into()))?;
    Ok(id)
}

fn index(value: WireU64) -> Result<usize, ControlError> {
    usize::try_from(value.get())
        .map_err(|_| ControlError::invalid_request("market_window.invalid_position"))
}

pub fn drag_snapshot(gesture: &Gesture) -> DragSnapshot {
    let active = gesture.active();
    DragSnapshot {
        pending: active.is_some(),
        cancelled: gesture.cancelled(),
        tab_id: active.map(|drag| WireU64::new(drag.tab().0)),
        source_window_id: active.map(|drag| WireU64::new(drag.source().0)),
    }
}

/// The bounded `workspace.windows` readback, joined with what the OS reported.
pub fn windows_snapshot(
    windows: &TabWindows,
    gesture: &Gesture,
    observed: &BTreeMap<WindowId, NativeObservation>,
) -> WindowsSnapshot {
    WindowsSnapshot {
        native_drop_targeting: if cfg!(windows) {
            "exposed_same_process_window"
        } else {
            "same_window_only"
        }
        .to_owned(),
        focused_window_id: Some(WireU64::new(windows.focused().0)),
        presented_window_id: Some(WireU64::new(windows.presented().0)),
        omitted_windows: WireU64::new(windows.windows().len().saturating_sub(MAX_WINDOWS) as u64),
        drag: drag_snapshot(gesture),
        windows: windows
            .windows()
            .iter()
            .take(MAX_WINDOWS)
            .map(|window| MarketWindowSnapshot {
                window_id: WireU64::new(window.id.0),
                selected_tab_id: WireU64::new(window.selected().0),
                ordered_tab_ids: window
                    .tabs()
                    .iter()
                    .take(MAX_TABS_PER_WINDOW)
                    .map(|id| WireU64::new(id.0))
                    .collect(),
                omitted_tabs: WireU64::new(
                    window.tabs().len().saturating_sub(MAX_TABS_PER_WINDOW) as u64
                ),
                observed: observed.get(&window.id).cloned(),
            })
            .collect(),
    }
}

/// Holds one placement per window until its native frame takes it: a
/// differing request for a window with one pending is refused.
pub fn admit_placement(
    pending: &mut BTreeMap<WindowId, PhysicalPlacement>,
    windows: &TabWindows,
    input: PlacementInput,
) -> Result<PlacementResult, ControlError> {
    let placement = input.placement.validate()?;
    let window = target_window(windows, input.window_id)?;
    if pending.get(&window).is_some_and(|held| *held != placement) {
        return Err(ControlError::invalid_request(
            "market_window.placement_pending",
        ));
    }
    pending.insert(window, placement);
    Ok(PlacementResult {
        window_id: WireU64::new(window.0),
        requested: placement,
    })
}

/// The workspace command for `operation`, and the window a `Select` asks to present.
fn window_command(
    operation: TabOperation,
    windows: &TabWindows,
) -> Result<(WindowCommand, Option<WindowId>), ControlError> {
    Ok(match operation {
        TabOperation::CancelDrag => (WindowCommand::CancelDrag, None),
        TabOperation::BeginDrag(input) => (
            WindowCommand::BeginDrag {
                tab: TabId(input.tab_id.get()),
            },
            None,
        ),
        TabOperation::Select(input) => {
            let window = WindowId(input.window_id.get());
            let tab = TabId(input.tab_id.get());
            (WindowCommand::Select { tab, window }, Some(window))
        }
        TabOperation::Close(input) => (
            WindowCommand::Close {
                window: target_window(windows, input.window_id)?,
            },
            None,
        ),
        TabOperation::Reorder(input) => (
            WindowCommand::Reorder {
                tab: TabId(input.tab_id.get()),
                position: index(input.position)?,
            },
            None,
        ),
        TabOperation::Detach(input) => (
            WindowCommand::Detach {
                tab: TabId(input.tab_id.get()),
            },
            None,
        ),
        TabOperation::Attach(input) => (
            WindowCommand::Attach {
                tab: TabId(input.tab_id.get()),
                window: WindowId(input.window_id.get()),
                position: index(input.position)?,
            },
            None,
        ),
    })
}

fn operation_result(outcome: WindowCommandResult, gesture: &Gesture) -> TabOperationResult {
    TabOperationResult {
        changed: outcome.changed,
        tab_id: outcome.tab.map(|id| WireU64::new(id.0)),
        source_window_id: outcome.source.map(|id| WireU64::new(id.0)),
        window_id: outcome.window.map(|id| WireU64::new(id.0)),
        position: outcome.position.map(|value| WireU64::new(value as u64)),
        drag: drag_snapshot(gesture),
    }
}

/// Applies `operation` to the arrangement. The window returned is the one a
/// `Select` asks the host to present before it restores the focused one.
pub fn operate_tabs<R: TabRuntime>(
    tabs: &mut Arrangement<R>,
    gesture: &mut Gesture,
    operation: TabOperation,
) -> Result<(TabOperationResult, Option<WindowId>), ControlError> {
    let (command, present) = window_command(operation, tabs.windows())?;
    let outcome = tabs
        .apply_window_command(command, gesture)
        .map_err(command_error)?;
    Ok((operation_result(outcome, gesture), present))
}

/// How a client reconciles an interrupted call: every one reads back in
/// `workspace.windows`.
pub const READBACKS: &[Readback] = &[
    windows(
        REORDER_CAPABILITY_ID,
        "windows[].ordered_tab_ids",
        "the source window lists the tab at the requested insertion index",
    ),
    windows(
        DETACH_CAPABILITY_ID,
        "windows[].ordered_tab_ids",
        "the result's new window owns the same tab identity",
    ),
    windows(
        ATTACH_CAPABILITY_ID,
        "windows[].ordered_tab_ids",
        "the destination lists the same tab at the requested index",
    ),
    windows(
        SELECT_CAPABILITY_ID,
        "windows[].selected_tab_id",
        "only the named window selects the requested tab",
    ),
    windows(
        BEGIN_DRAG_CAPABILITY_ID,
        "drag",
        "pending is true with the source and tab, and ownership and order are unchanged",
    ),
    windows(
        CANCEL_DRAG_CAPABILITY_ID,
        "drag",
        "pending is false and cancelled is true after an active gesture was cancelled, without changing ownership or order",
    ),
    windows(
        CLOSE_WINDOW_CAPABILITY_ID,
        "windows",
        "the closed window is absent and all of its tabs survive in the result's survivor; final-window exit is refused",
    ),
    windows(
        PLACE_WINDOW_CAPABILITY_ID,
        "windows[].observed",
        "native viewport observations report actual placement after OS handling, independently of request acceptance",
    ),
];

const fn windows(capability: &'static str, field: &'static str, applied: &'static str) -> Readback {
    snapshot(
        capability,
        IdempotencyPolicy::Required,
        WINDOWS_SCOPE_ID,
        field,
        applied,
        PROOF,
    )
}

const PROOF: &[&str] =
    &["market_window_operations_validate_authority_preserve_identity_and_replay_safely"];

pub fn documents() -> Vec<(&'static str, serde_json::Value)> {
    use quantick_control::schema::generated_schema as schema;
    vec![
        (
            "workspace-windows-v1.schema.json",
            schema::<WindowsSnapshot>(),
        ),
        ("market-tab-input-v1.schema.json", schema::<TabInput>()),
        (
            "market-tab-reorder-input-v1.schema.json",
            schema::<ReorderInput>(),
        ),
        (
            "market-tab-attach-input-v1.schema.json",
            schema::<AttachInput>(),
        ),
        (
            "market-tab-select-input-v1.schema.json",
            schema::<SelectInput>(),
        ),
        (
            "market-tab-operation-result-v1.schema.json",
            schema::<TabOperationResult>(),
        ),
        (
            "native-window-target-v1.schema.json",
            schema::<WindowTarget>(),
        ),
        (
            "native-window-placement-input-v1.schema.json",
            schema::<PlacementInput>(),
        ),
        (
            "native-window-placement-result-v1.schema.json",
            schema::<PlacementResult>(),
        ),
    ]
}

/// UI behaviours this module performs; joined into the matrix by the manifest's `ui: BEHAVIOURS`.
pub const BEHAVIOURS: &[UiBehaviour] = &[
    UiBehaviour {
        id: "window.move",
        title: "Move or resize the native window",
        reach: "free title-strip drag space and native window edges; scene tab_strip.drag names the drag surface",
        keys: &[(
            Source::Authored,
            "native title-strip drag and window-edge resize gestures",
        )],
        mapping: Mapping::Capabilities(&["layout.window.placement.set"]),
    },
    UiBehaviour {
        id: "tab.market.activate",
        title: "Switch to another market tab",
        reach: "market title strip and its overflow menu; Ctrl+Tab and Ctrl+Shift+Tab",
        keys: &[
            (Source::TabAction, "Activate"),
            (Source::Hotkey, "NEXT_TAB_SHORTCUT"),
            (Source::Hotkey, "PREVIOUS_TAB_SHORTCUT"),
        ],
        mapping: Mapping::Capabilities(&["layout.market_tab.select"]),
    },
    UiBehaviour {
        id: "tab.market.transfer",
        title: "Reorder, detach or attach a market tab",
        reach: "drag a market chip within its strip, outside it, or onto another exposed window strip",
        keys: &[(
            Source::Authored,
            "native market-tab drag and insertion marker",
        )],
        mapping: Mapping::Capabilities(&[
            "layout.market_tab.reorder",
            "layout.market_tab.detach",
            "layout.market_tab.attach",
        ]),
    },
    UiBehaviour {
        id: "tab.market.drag.cancel",
        title: "Cancel a staged market-tab drag",
        reach: "Escape while dragging a market chip",
        keys: &[(
            Source::Authored,
            "native market-tab staged gesture and Escape",
        )],
        mapping: Mapping::Capabilities(&[
            "layout.market_tab.drag.begin",
            "layout.market_tab.drag.cancel",
        ]),
    },
    UiBehaviour {
        id: "window.close_preserving_tabs",
        title: "Close one native window and retain every market in a sibling",
        reach: "native window close while sibling windows exist",
        keys: &[(Source::Authored, "native close-to-survivor lifecycle")],
        mapping: Mapping::Capabilities(&["layout.window.close"]),
    },
    UiBehaviour {
        id: "tab.market.close",
        title: "Close the active market tab",
        reach: "tab strip chip, Ctrl+W",
        keys: &[
            (Source::TabAction, "Close"),
            (Source::Hotkey, "CLOSE_TAB_SHORTCUT"),
        ],
        mapping: Mapping::Capabilities(&["tab.close"]),
    },
];

#[cfg(test)]
#[path = "market_windows_tests.rs"]
mod tests;
