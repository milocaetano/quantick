//! The cockpit tier's canvas capabilities: rearranging the trader's charts.
//!
//! Every one of these calls the same function the menu and the keyboard call.
//! That is the point rather than a tidiness preference: a capability with its
//! own copy of "apply a layout" would drift from the one a click takes, and
//! the drift would be an assistant and a trader disagreeing about what the
//! canvas is currently showing.
//!
//! They live under the `cockpit` effect, which the `annotator` profile does
//! **not** inherit. The annotate tier's consent text tells the trader that
//! nothing granted there can rearrange their window; a capability that arrived
//! under a grant whose own words deny it would be a trust bug with no surface
//! to find it on.
//!
//! The calls validate, refuse and answer here; the window lends them its
//! layout book through the [`Layouts`] family's [`LayoutOwner`] and each tab through [`LayoutTab`],
//! whose every act is the one the window's own gesture makes.

use crate::call::{Call, CallCx, CallSpec, dock_call};
use crate::lend::{Family, Lend};
use crate::owner_fault::OwnerFault;
use crate::{JournalAccess, TabDirectory, tabs::tab_closed};
use quantick_chart::state::{BarConfiguration, BarKind, SpecSelector};
use quantick_chart_interaction::pane::PaneSide;
use quantick_control::registry::IdempotencyPolicy::{self, Optional};
use quantick_control::{
    envelope::ActorKind, error::ControlError, registry::RegistryError, wire::WireU64,
};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::authority::{
    DURABLE, LAYOUT_PERMISSIONS, SNAPSHOT_CAPABILITY_ID, Spec, TRANSIENT,
};
use quantick_control_wire::canvas::REARRANGE_STALE;
use quantick_control_wire::held::Invariant as _;
use quantick_control_wire::readback::{
    EVERY_OPTIONAL_TEST, Expect, Readback, UNKNOWN_OUTCOME_TEST, snapshot,
};
use quantick_control_wire::{chart, workspace};
use quantick_operability::{Mapping, Source, UiBehaviour};
use quantick_workspace::canvas_layout::{self, LayoutPreset};
use quantick_workspace::layout_document::{LayoutBook, LayoutError, LayoutId};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use quantick_control_host::authority::LAYOUT_MODULE_ID;
pub use quantick_control_wire::workspace::{
    APPLY_PRESET_CAPABILITY_ID, ApplyPresetInput, BAR_SPEC_CAPABILITY_ID, LayoutTabSnapshot,
    LayoutTabTarget, MOVE_PANE_CAPABILITY_ID, MovePaneInput, SwitchLayoutTabInput,
    TAB_CREATE_CAPABILITY_ID, TAB_SWITCH_CAPABILITY_ID, TabTarget,
};
use quantick_control_wire::workspace::{COLLAPSE_CAPABILITY_ID, FLOW_COLLAPSE_CAPABILITY_ID};

mod stack;
pub(crate) mod v2;

pub const RESIZE_CAPABILITY_ID: &str = "layout.pane.resize";
pub const EXPAND_CAPABILITY_ID: &str = "layout.pane.expand";
pub const FLOW_EXPAND_CAPABILITY_ID: &str = "layout.flow.expand";
pub const FOCUS_CAPABILITY_ID: &str = "layout.focus.set";
pub const INTERVAL_CAPABILITY_ID: &str = "layout.pane.set_interval";
pub const TAB_RENAME_CAPABILITY_ID: &str = "layout.tab.rename";
pub const OPEN_STRIP_CAPABILITY_ID: &str = "layout.strip.open";
pub const RESIZE_PAIR_CAPABILITY_ID: &str = "layout.pane.resize_pair";

/// Set the context column's share of the canvas.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
pub struct ResizeInput {
    #[serde(flatten)]
    pub target: TabTarget,
    /// The share, 0..1. Held inside the same floor a drag is held to, so a
    /// call cannot reach a width a hand could not.
    pub fraction: f64,
}

/// Focus one pane: the chart the chrome speaks for and commands land on.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
pub struct FocusInput {
    #[serde(flatten)]
    pub target: TabTarget,
    /// The pane's address. `0` is the flow pane.
    pub pane: WireU64,
}

/// Set one context chart's timeframe.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
pub struct IntervalInput {
    #[serde(flatten)]
    pub target: TabTarget,
    /// The pane's address. `0` is the flow pane, which the toolbar governs.
    pub pane: WireU64,
    /// The interval in milliseconds.
    pub interval_ms: i64,
}

/// Set any pane's complete alternative-bar rule.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
pub struct BarSpecInput {
    #[serde(flatten)]
    pub target: TabTarget,
    /// The pane's address (`0` is the flow pane).
    pub pane: WireU64,
    /// The same stable spelling configuration and workspace files use, such
    /// as `tick:50`, `time:60000`, or `trades:2000`.
    pub spec: String,
}

/// Add a layout tab and switch to it.
#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
pub struct CreateLayoutTabInput {
    /// What to call it. Omitted: the first free `Layout N`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// Rename a layout tab.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
pub struct RenameLayoutTabInput {
    #[serde(flatten)]
    pub target: LayoutTabTarget,
    /// The new name.
    pub new_name: String,
}

/// Open the layout strip over the focused chart.
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OpenLayoutStripInput {}

/// The strip that stands open, and the layouts it lists.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct OpenLayoutStripResult {
    pub tab_id: WireU64,
    /// The pane it lies over (`0` is the flow pane).
    pub pane: WireU64,
    pub layouts: Vec<LayoutTabSnapshot>,
}

/// What every layout-tab call answers with: the strip as it now stands.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct LayoutTabResult {
    pub active_layout_id: WireU64,
    pub active_layout_name: String,
    pub layouts: Vec<LayoutTabSnapshot>,
    /// Whether the call changed anything. `false` is a real answer:
    /// switching to the layout already showing is a no-op, not a failure.
    pub changed: bool,
}

/// What every layout call answers with: the arrangement as it now stands.
///
/// Echoed back rather than assumed, so a client never has to guess whether a
/// call it made is the reason the canvas looks the way it does.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct LayoutResult {
    /// The tab that changed.
    pub tab_id: WireU64,
    /// The preset the canvas now matches.
    pub preset_id: String,
    /// How many panes it draws.
    pub pane_count: WireU64,
    /// The focused pane's address.
    pub focused_pane: WireU64,
    /// The context column's share of the canvas.
    pub fraction: f64,
    /// Whether the context column is collapsed to its rail.
    pub collapsed: bool,
    /// Whether the flow pane is folded against the right rail.
    pub flow_collapsed: bool,
    /// Whether the call changed anything. `false` is a real answer: applying
    /// the layout that is already showing is a no-op, not a failure.
    pub changed: bool,
}

/// What a stale caller can do to the layout strip.
const TAB_STALE: Option<&str> = Some(
    "Switching, creating or renaming a layout removes no work: every layout keeps its indicators and drawings while another is showing. A stale caller can only show the wrong layout, which the result it gets back names.",
);

/// A layout call: a saved cockpit change under the layout grant, traced.
const fn layout(
    id: &'static str,
    title: &'static str,
    description: &'static str,
    stale_input_safety: Option<&'static str>,
) -> CallSpec {
    CallSpec::traced(Spec {
        id,
        module: LAYOUT_MODULE_ID,
        title,
        description,
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety,
        posture: DURABLE,
        pagination: None,
    })
}

/// One tab's canvas as a layout call answers it.
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasReading {
    /// The preset the canvas matches.
    pub preset_id: &'static str,
    /// How many panes it draws.
    pub pane_count: usize,
    /// The focused pane's address.
    pub focused_pane: usize,
    /// The context column's share of the canvas.
    pub fraction: f32,
    /// Whether the context column is put away.
    pub collapsed: bool,
    /// Whether the flow pane is put away.
    pub flow_collapsed: bool,
}

/// One tab, as the layout calls read and change it. Every act is the one the
/// tab's own divider, rail, menu or header makes.
pub trait LayoutTab {
    /// The canvas as it stands.
    fn reading(&self) -> CanvasReading;
    /// Whether the tab has a pane at `pane`.
    fn has_pane(&self, pane: usize) -> bool;
    /// The pane holding focus, as the strip and the keyboard read it.
    fn focused_side(&self) -> PaneSide;
    /// The canvas width the tab last drew at; zero before its first draw.
    fn last_canvas_width(&self) -> f32;
    /// Lay the canvas out as `preset`; answers whether anything changed.
    fn pick_preset(&mut self, preset: &'static LayoutPreset) -> bool;
    /// Store the context column's share; answers whether it changed.
    fn set_split_fraction(&mut self, fraction: f32) -> bool;
    /// The context column's fold (`CanvasState::fold_context`): the
    /// menu's and the divider's beside a flow pane; with none, an expand
    /// opens every rail as a restore does.
    fn set_context_collapsed(&mut self, collapsed: bool) -> bool;
    /// Whether this layout gives the flow pane a rail to collapse to: it
    /// holds charts beside the flow pane, or the flow pane stands docked
    /// beside charts.
    fn flow_has_rail(&self) -> bool;
    /// The flow pane's collapse.
    fn set_flow_collapsed(&mut self, collapsed: bool) -> bool;
    /// Whether the pane at `side` is drawn.
    fn shows(&self, side: PaneSide) -> bool;
    /// Move focus to `side`; answers whether it moved.
    fn focus(&mut self, side: PaneSide) -> bool;
    /// The bar selection of the chart at `pane`.
    fn bars_mut(&mut self, pane: usize) -> Option<&mut SpecSelector>;
    /// The toolbar's and the REC popover's one bar-spec path.
    fn set_pane_bar_spec(
        &mut self,
        pane: usize,
        spec: BarConfiguration,
    ) -> Result<bool, OwnerFault>;
    /// Drag the seam between two stacked context panes to `fraction` of the
    /// column; `None` while the stack is not drawn.
    fn resize_context_pair(
        &mut self,
        tab_id: u64,
        pair: (u64, u64),
        fraction: f32,
        actor: ActorKind,
    ) -> Option<Result<(f32, bool), OwnerFault>>;
}

/// What the window lends the layout calls: the book and the tabs, reached
/// through the lent owner and never the window itself.
pub trait LayoutOwner: TabDirectory {
    /// The saved layouts the strip shows.
    fn layout_book(&self) -> &LayoutBook;
    /// The layout the focused pane shows: the one the strip lights.
    fn focused_pane_layout(&self) -> LayoutId;
    /// How many indicators the focused pane shows under `layout`.
    fn shown_count(&self, layout: LayoutId) -> usize;
    /// The strip's switch for one pane.
    fn switch_pane_layout(
        &mut self,
        tab_id: u64,
        side: PaneSide,
        layout: LayoutId,
    ) -> Result<bool, LayoutError>;
    /// The strip's create, on the focused pane.
    fn create_layout(&mut self, name: Option<&str>) -> Result<LayoutId, LayoutError>;
    /// The strip's rename.
    fn rename_layout(&mut self, layout: LayoutId, name: &str) -> Result<bool, LayoutError>;
    /// Open the strip over the focused pane's chart; `false` when that chart has
    /// none on screen or the hand is busy.
    fn open_layout_strip(&mut self) -> bool;
    /// The window menu's reposition, which moves the slot bookkeeping and
    /// the drawing keys with the pane.
    fn move_context_pane(&mut self, tab_id: u64, from: usize, to: usize) -> bool;
    /// The tab at `index`; `None` once it closed.
    fn layout_tab(&mut self, index: usize) -> Option<&mut dyn LayoutTab>;
}

/// The layout family: every call borrows the window's [`LayoutOwner`] for
/// the length of one call.
pub struct Layouts;

impl Family for Layouts {
    type Lent<'a> = Box<dyn LayoutOwner + 'a>;
}

/// The strip as the control plane reports it — one reading for the layout
/// calls and `observe.workspace` alike, with `active` on the layout the strip
/// lights or on one a call addressed. Counts are what the focused pane shows,
/// its tab's copy, as the chart does.
pub fn layout_tabs(
    book: &LayoutBook,
    active: LayoutId,
    shown_count: impl Fn(LayoutId) -> usize,
) -> Vec<LayoutTabSnapshot> {
    book.layouts()
        .iter()
        .map(|layout| LayoutTabSnapshot {
            layout_id: WireU64::new(layout.id.0),
            name: layout.name.clone(),
            active: layout.id == active,
            indicator_count: WireU64::new(shown_count(layout.id) as u64),
        })
        .collect()
}

pub fn register<H: Lend<Layouts> + ?Sized, A: JournalAccess>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    both::<ApplyPresetInput, H, A>(registry)?;
    both::<MovePaneInput, H, A>(registry)?;
    dock_call::<ResizeInput, _, _>(registry)?;
    dock_call::<v2::ResizeInputV2, _, _>(registry)?;
    both::<Fold<false, true>, H, A>(registry)?;
    both::<Fold<false, false>, H, A>(registry)?;
    both::<Fold<true, true>, H, A>(registry)?;
    both::<Fold<true, false>, H, A>(registry)?;
    both::<FocusInput, H, A>(registry)?;
    both::<IntervalInput, H, A>(registry)?;
    both::<BarSpecInput, H, A>(registry)?;
    dock_call::<ResizePairInput, _, _>(registry)?;
    dock_call::<SwitchLayoutTabInput, _, _>(registry)?;
    dock_call::<CreateLayoutTabInput, _, _>(registry)?;
    dock_call::<RenameLayoutTabInput, _, _>(registry)?;
    dock_call::<OpenLayoutStripInput, _, _>(registry)?;
    // `layout.tab.delete` is deliberately not registered: it destroys an
    // indicator set, and no effect policy allows a destructive capability yet
    // (`contract.rs`, `allows_destructive: false`); the strip and menu delete.
    Ok(())
}

/// Dock `C` at version 1 and, with the share it answers exact, at version 2
/// ([`v2`]).
fn both<C, H, A>(registry: &mut ActionRegistry<H, A>) -> Result<(), RegistryError>
where
    C: Call<H, Answer = LayoutResult>,
    H: Lend<Layouts> + ?Sized,
    A: JournalAccess,
{
    dock_call::<C, H, A>(registry)?;
    dock_call::<v2::V2<C>, H, A>(registry)
}

/// The tab a call resolved, or the refusal every tab-scoped action gives
/// once it is gone.
fn tab_at<H: LayoutOwner + ?Sized>(
    app: &mut H,
    index: usize,
) -> Result<&mut dyn LayoutTab, ControlError> {
    app.layout_tab(index).ok_or_else(tab_closed)
}

/// `subject` is the layout the call acted on, when it named a pane; `None`
/// answers about the focused pane, which is what a rename or a delete moved
/// nothing away from.
fn tab_result<H: LayoutOwner + ?Sized>(
    app: &H,
    changed: bool,
    subject: Option<LayoutId>,
) -> LayoutTabResult {
    let subject = subject.unwrap_or_else(|| app.focused_pane_layout());
    let book = app.layout_book();
    let active = book.get(subject).unwrap_or_else(|| book.active());
    LayoutTabResult {
        active_layout_id: WireU64::new(active.id.0),
        active_layout_name: active.name.clone(),
        layouts: layout_tabs(book, active.id, |id| app.shown_count(id)),
        changed,
    }
}

fn resolve_layout_tab<H: LayoutOwner + ?Sized>(
    app: &H,
    target: &LayoutTabTarget,
) -> Result<LayoutId, ControlError> {
    let book = app.layout_book();
    let by_id = target
        .layout_id
        .map(|id| LayoutId(id.get()))
        .map(|id| {
            book.on_strip(id)
                .map(|layout| layout.id)
                .ok_or_else(|| ControlError::invalid_request(format!("no layout has id {}", id.0)))
        })
        .transpose()?;
    let by_name = target
        .name
        .as_deref()
        .map(|name| {
            book.by_name(name).map(|layout| layout.id).ok_or_else(|| {
                ControlError::invalid_request(format!("no layout is called {name:?}"))
            })
        })
        .transpose()?;
    match (by_id, by_name) {
        (Some(id), Some(named)) if id != named => Err(ControlError::invalid_request(
            "layout_id and name name different layouts",
        )),
        (Some(id), _) | (None, Some(id)) => Ok(id),
        // Omitted: the layout the focused pane shows — the one the strip
        // lights, never the book's own default.
        (None, None) => Ok(app.focused_pane_layout()),
    }
}

fn layout_error(error: LayoutError) -> ControlError {
    ControlError::invalid_request(error.to_string())
}

fn no_pane(pane: usize) -> ControlError {
    ControlError::invalid_request(format!("this tab has no pane at address {pane}"))
}

impl<H: Lend<Layouts> + ?Sized> Call<H> for SwitchLayoutTabInput {
    type Input = Self;
    type Answer = LayoutTabResult;
    const SPEC: CallSpec = layout(
        TAB_SWITCH_CAPABILITY_ID,
        "Switch layout tab",
        "Puts one of the workspace's layouts on one pane — the focused pane of the active tab unless `tab_id`/`pane` name another: its indicators replace what that chart shows, and its drawings stay, being the market's. Panes on other layouts are untouched. The same call the strip's click and Alt+1..9 make.",
        TAB_STALE,
    );

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<LayoutTabResult, ControlError> {
        let app = &mut *host.lend();
        let id = resolve_layout_tab(app, &input.layout)?;
        let index = crate::tab_index(app, input.tab_id)?;
        let tab = tab_at(app, index)?;
        let side = match input.pane {
            Some(pane) => {
                let pane = pane.get() as usize;
                if !tab.has_pane(pane) {
                    return Err(no_pane(pane));
                }
                PaneSide::from_index(pane)
            }
            None => tab.focused_side(),
        };
        let tab_id = app.tab_id_at(index);
        let changed = app
            .switch_pane_layout(tab_id, side, id)
            .map_err(layout_error)?;
        Ok(tab_result(app, changed, Some(id)))
    }
}

impl<H: Lend<Layouts> + ?Sized> Call<H> for CreateLayoutTabInput {
    type Input = Self;
    type Answer = LayoutTabResult;
    const SPEC: CallSpec = layout(
        TAB_CREATE_CAPABILITY_ID,
        "Create layout tab",
        "Adds an empty layout after the others and puts it on one pane — the focused pane of the active tab, the way the strip's + does. The panes on other layouts are untouched.",
        TAB_STALE,
    );

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<LayoutTabResult, ControlError> {
        let app = &mut *host.lend();
        let id = app
            .create_layout(input.name.as_deref())
            .map_err(layout_error)?;
        Ok(tab_result(app, true, Some(id)))
    }
}

impl<H: Lend<Layouts> + ?Sized> Call<H> for RenameLayoutTabInput {
    type Input = Self;
    type Answer = LayoutTabResult;
    const SPEC: CallSpec = layout(
        TAB_RENAME_CAPABILITY_ID,
        "Rename layout tab",
        "Renames one layout. Names are unique within the workspace and bounded to what a tab can show.",
        TAB_STALE,
    );

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<LayoutTabResult, ControlError> {
        let app = &mut *host.lend();
        let id = resolve_layout_tab(app, &input.target)?;
        let changed = app
            .rename_layout(id, &input.new_name)
            .map_err(layout_error)?;
        Ok(tab_result(app, changed, None))
    }
}

impl<H: Lend<Layouts> + ?Sized> Call<H> for OpenLayoutStripInput {
    type Input = Self;
    type Answer = OpenLayoutStripResult;
    const SPEC: CallSpec = CallSpec::traced(Spec {
        posture: TRANSIENT,
        ..layout(
            OPEN_STRIP_CAPABILITY_ID,
            "Open the layout strip",
            "Opens the layout strip over the foot of the focused chart, as a click on the chart's layout label and Alt+0 do, and answers the layouts it lists. It closes on Escape, on a pick, or shortly after the pointer leaves it; nothing is saved. While Home covers the chart nothing shows: the call is refused, or the strip opens for when Home leaves, so leave Home first. Refused while the focused chart has no label (it floats or is folded), while a mouse button is down and just after an axis drag. Pick with layout.tab.switch.",
            Some("Opening the strip changes no layout and no chart."),
        )
        .spec
    });

    fn run<A: JournalAccess>(
        _: Self,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<OpenLayoutStripResult, ControlError> {
        let app = &mut *host.lend();
        if !app.open_layout_strip() {
            return Err(ControlError::invalid_request(
                "the focused chart shows no layout label, a mouse button is down, or an axis was just dragged",
            ));
        }
        let index = app.active_tab_index();
        let pane = tab_at(app, index)?.focused_side().index();
        let layouts = tab_result(app, true, None).layouts;
        Ok(OpenLayoutStripResult {
            tab_id: WireU64::new(app.tab_id_at(index)),
            pane: WireU64::new(pane as u64),
            layouts,
        })
    }
}

/// Which tab a call names, as an index into the open strip.
///
/// A tab id that no longer exists is refused rather than resolved to the
/// active one: a caller that named a tab meant that tab, and quietly acting on
/// a different market is the worst answer available.
fn tab_index<H: LayoutOwner + ?Sized>(app: &H, target: TabTarget) -> Result<usize, ControlError> {
    crate::tab_index(app, target.tab_id)
}

fn result<H: LayoutOwner + ?Sized>(
    app: &mut H,
    index: usize,
    changed: bool,
) -> Result<LayoutResult, ControlError> {
    let tab_id = app.tab_id_at(index);
    let reading = tab_at(app, index)?.reading();
    Ok(LayoutResult {
        tab_id: WireU64::new(tab_id),
        preset_id: reading.preset_id.to_owned(),
        pane_count: WireU64::new(reading.pane_count as u64),
        focused_pane: WireU64::new(reading.focused_pane as u64),
        fraction: f64::from(reading.fraction),
        collapsed: reading.collapsed,
        flow_collapsed: reading.flow_collapsed,
        changed,
    })
}

impl<H: Lend<Layouts> + ?Sized> Call<H> for ApplyPresetInput {
    type Input = Self;
    type Answer = LayoutResult;
    const SPEC: CallSpec = layout(
        APPLY_PRESET_CAPABILITY_ID,
        "Apply a layout preset",
        "Switches the canvas to a named arrangement from the layout registry — the same registry the toolbar picker and the window menu read.",
        REARRANGE_STALE,
    );

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<LayoutResult, ControlError> {
        let app = &mut *host.lend();
        let index = tab_index(app, input.target)?;
        let preset = preset_by_id(&input.preset_id)?;
        let changed = tab_at(app, index)?.pick_preset(preset);
        result(app, index, changed)
    }
}

/// The preset named `id`, or the refusal naming it.
fn preset_by_id(id: &str) -> Result<&'static LayoutPreset, ControlError> {
    canvas_layout::preset(id).ok_or_else(|| {
        ControlError::invalid_request(format!(
            "no layout preset is named {id}; `describe` lists them"
        ))
    })
}

impl<H: Lend<Layouts> + ?Sized> Call<H> for MovePaneInput {
    type Input = Self;
    type Answer = LayoutResult;
    const SPEC: CallSpec = layout(
        MOVE_PANE_CAPABILITY_ID,
        "Move a chart within the stack",
        "Moves one context chart up or down the column beside the heatmap. The flow pane does not move: its column is the one thing every preset agrees on.",
        REARRANGE_STALE,
    );

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<LayoutResult, ControlError> {
        let app = &mut *host.lend();
        let index = tab_index(app, input.target)?;
        let (from, to) = (input.from.get() as usize, input.to.get() as usize);
        tab_at(app, index)?;
        let tab_id = app.tab_id_at(index);
        // The one reposition path — the same call the window menu takes, which
        // moves the slot bookkeeping and the drawing keys with the pane.
        let changed = app.move_context_pane(tab_id, from, to);
        result(app, index, changed)
    }
}

impl<H: Lend<Layouts> + ?Sized> Call<H> for ResizeInput {
    type Input = Self;
    type Answer = LayoutResult;
    const SPEC: CallSpec = layout(
        RESIZE_CAPABILITY_ID,
        "Resize the context column",
        "Sets the context column's share of the canvas, held inside the same floor a divider drag is held to.",
        REARRANGE_STALE,
    );

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<LayoutResult, ControlError> {
        let app = &mut *host.lend();
        let index = tab_index(app, input.target)?;
        let tab = tab_at(app, index)?;
        // The descriptor promises a call cannot reach a width a hand could not,
        // and that promise moved when the floor did: `clamp_pane_fraction` is a
        // 0..1 sanity clamp now, and the width floor lives in the splitter, which
        // a stored fraction never passes through. Left as it was, `fraction: 0.0`
        // stored a zero the canvas did not draw — and the trader's next divider
        // nudge, computing from that zero, collapsed the column instead of
        // widening it.
        //
        // A width the trader could not drag to is refused rather than clamped: a
        // caller that asked for a fifth of a pane meant something, and silently
        // giving them a different width is how a client and a canvas come to
        // disagree about what is on screen.
        let asked = canvas_layout::clamp_pane_fraction(input.fraction as f32);
        let floor = canvas_layout::MIN_PANE_WIDTH_PX;
        let canvas = tab.last_canvas_width();
        if canvas > 0.0 {
            let wanted_px = asked * canvas;
            if wanted_px < floor || canvas - wanted_px < floor {
                return Err(ControlError::invalid_request(format!(
                    "a share of {asked} leaves a pane under the {floor}px floor on this                  {canvas}px canvas; collapse the column instead of squeezing it away"
                )));
            }
        }
        let changed = tab.set_split_fraction(asked);
        result(app, index, changed)
    }
}

/// The four folds, which share [`TabTarget`]: the context column
/// (`FLOW = false`) or the flow pane, collapsed or expanded.
pub struct Fold<const FLOW: bool, const COLLAPSED: bool>;

/// [`Fold`]'s specs, by `FLOW` then `COLLAPSED`.
const FOLDS: [[CallSpec; 2]; 2] = [
    [
        layout(
            EXPAND_CAPABILITY_ID,
            "Expand the context column",
            "Brings the context charts back at the width they had before they were collapsed.",
            REARRANGE_STALE,
        ),
        layout(
            COLLAPSE_CAPABILITY_ID,
            "Collapse the context column",
            "Puts the context charts away, leaving the rail that brings them back. The width they had is kept, so expanding returns the layout the trader chose.",
            REARRANGE_STALE,
        ),
    ],
    [
        layout(
            FLOW_EXPAND_CAPABILITY_ID,
            "Expand the flow chart",
            "Restores the right flow chart at its previous width.",
            REARRANGE_STALE,
        ),
        layout(
            FLOW_COLLAPSE_CAPABILITY_ID,
            "Collapse the flow chart",
            "Folds the right flow chart to a draggable rail and preserves its width for reopening.",
            REARRANGE_STALE,
        ),
    ],
];

impl<H: Lend<Layouts> + ?Sized, const FLOW: bool, const COLLAPSED: bool> Call<H>
    for Fold<FLOW, COLLAPSED>
{
    type Input = TabTarget;
    type Answer = LayoutResult;
    const SPEC: CallSpec = FOLDS[FLOW as usize][COLLAPSED as usize];

    fn run<A: JournalAccess>(
        input: TabTarget,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<LayoutResult, ControlError> {
        let app = &mut *host.lend();
        let index = tab_index(app, input)?;
        let tab = tab_at(app, index)?;
        let changed = if FLOW {
            if !tab.flow_has_rail() {
                return Err(ControlError::invalid_request(
                    "the flow pane has no right rail in this layout",
                ));
            }
            tab.set_flow_collapsed(COLLAPSED)
        } else {
            // The canvas model's context fold: the menu's and the divider's
            // beside a flow pane; with none, an expand opens every rail as a
            // restore does.
            tab.set_context_collapsed(COLLAPSED)
        };
        result(app, index, changed)
    }
}

impl<H: Lend<Layouts> + ?Sized> Call<H> for FocusInput {
    type Input = Self;
    type Answer = LayoutResult;
    const SPEC: CallSpec = layout(
        FOCUS_CAPABILITY_ID,
        "Focus a chart",
        "Moves focus to one pane: the chart the status bar speaks for, and the one an indicator or drawing command lands on.",
        REARRANGE_STALE,
    );

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<LayoutResult, ControlError> {
        let app = &mut *host.lend();
        let index = tab_index(app, input.target)?;
        let pane = input.pane.get() as usize;
        let tab = tab_at(app, index)?;
        if !tab.has_pane(pane) {
            return Err(no_pane(pane));
        }
        let wanted = PaneSide::from_index(pane);
        // A hidden pane cannot hold focus (`focused_side` would answer another),
        // so saying yes to it would report a change that never happened.
        if !tab.shows(wanted) {
            return Err(ControlError::invalid_request(format!(
                "the pane at address {pane} is not on screen: expand it before focusing it"
            )));
        }
        let changed = tab.focus(wanted);
        result(app, index, changed)
    }
}

impl<H: Lend<Layouts> + ?Sized> Call<H> for IntervalInput {
    type Input = Self;
    type Answer = LayoutResult;
    const SPEC: CallSpec = layout(
        INTERVAL_CAPABILITY_ID,
        "Set a chart's timeframe",
        "Sets one context chart's interval, the same value its own header selector writes.",
        REARRANGE_STALE,
    );

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<LayoutResult, ControlError> {
        let app = &mut *host.lend();
        let asked = quantick_engine::bar_registry::BUILTIN_BARS
            .find("time")
            .invariant("registered time definition")
            .configure(input.interval_ms.into(), None)
            .map_err(|_| {
                ControlError::invalid_request(format!(
                    "an interval of {} ms is outside the range a chart accepts",
                    input.interval_ms
                ))
            })?;
        let index = tab_index(app, input.target)?;
        let pane = input.pane.get() as usize;
        if pane == 0 {
            return Err(ControlError::invalid_request(
                "the flow pane's bars are set by its header's bars control or layout.pane.set_bar_spec, not by an interval"
                    .to_owned(),
            ));
        }
        let Some(bars) = tab_at(app, index)?.bars_mut(pane) else {
            return Err(ControlError::invalid_request(format!(
                "this tab has no context chart at address {pane}"
            )));
        };
        let changed = bars.retained(BarKind::Time) != &asked;
        bars.update(
            quantick_engine::bar_selection::SelectionCommand::Replace(asked),
            quantick_engine::bar_selection::BarInputAvailability::PRINTS,
        )
        .map_err(|error| ControlError::invalid_request(error.to_string()))?;
        result(app, index, changed)
    }
}

impl<H: Lend<Layouts> + ?Sized> Call<H> for BarSpecInput {
    type Input = Self;
    type Answer = LayoutResult;
    const SPEC: CallSpec = layout(
        BAR_SPEC_CAPABILITY_ID,
        "Set a chart's bar rule",
        "Sets one pane's complete alternative-bar rule through the same recut path the toolbar and recording popover use.",
        REARRANGE_STALE,
    );

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<LayoutResult, ControlError> {
        let app = &mut *host.lend();
        let spec = quantick_engine::bar_registry::BUILTIN_BARS
            .parse(&input.spec)
            .map_err(|error| ControlError::invalid_request(format!("invalid bar spec: {error}")))?;
        let index = tab_index(app, input.target)?;
        let pane = input.pane.get() as usize;
        let tab = tab_at(app, index)?;
        if !tab.has_pane(pane) {
            return Err(no_pane(pane));
        }
        let changed = tab.set_pane_bar_spec(pane, spec).map_err(crate::invalid)?;
        result(app, index, changed)
    }
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct ResizePairInput {
    #[serde(flatten)]
    pub target: TabTarget,
    /// Stable pane IDs from workspace.summary, in upper/lower order.
    pub upper_pane_id: WireU64,
    pub lower_pane_id: WireU64,
    /// Divider position in the whole context column, top=0 and bottom=1.
    /// At most six decimal places. The applied position obeys both neighbor floors.
    pub fraction: quantick_control::wire::CanonicalDecimal,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ResizePairResult {
    pub tab_id: WireU64,
    pub upper_pane_id: WireU64,
    pub lower_pane_id: WireU64,
    /// Applied divider position, including any floor clamp.
    pub fraction: quantick_control::wire::CanonicalDecimal,
    pub changed: bool,
}

/// The adjacent-charts call as the registry lists it.
pub const RESIZE_PAIR: CallSpec = layout(
    RESIZE_PAIR_CAPABILITY_ID,
    "Resize adjacent context charts",
    "Moves the divider between the named upper and lower context panes. Uses the same neighbor floors as a pointer drag, keeps other boundaries and column width unchanged, and returns the applied position. The current stack must have been drawn.",
    Some(
        "Stable pane IDs must still name adjacent visible charts; otherwise the request is refused before any height changes.",
    ),
);

/// The scene reports the same splitter's current bounds after an uncertain call.
pub const READBACK: Readback = Readback {
    capability: RESIZE_PAIR_CAPABILITY_ID,
    policy: IdempotencyPolicy::Optional,
    read: SNAPSHOT_CAPABILITY_ID,
    scope: Some(quantick_control_wire::scene::CONTROLS_SCOPE_ID),
    event: None,
    field: "controls[].bounds",
    applied_when: "the addressed context divider's bounds reflect the applied vertical position",
    proven_by: &["every_reachable_optional_row_replays_a_dropped_answer_and_begins_once"],
    replay: Some(quantick_control_wire::readback::Replay::Stateful),
};

/// Version 2 of the layout calls answers the share exactly, and v1 stays.
pub const LAYOUT_V2_TEST: &str = "every_v2_layout_call_answers_the_share_as_a_decimal_string";

pub const LAYOUT_PROOF: &[&str] = &[EVERY_OPTIONAL_TEST, LAYOUT_V2_TEST];

/// A version-1 answer the wire refuses still reaches its client, as the
/// refusal that says the call may have acted; collapse is the call that
/// answers one.
pub const LAYOUT_COLLAPSE_PROOF: &[&str] = &[
    EVERY_OPTIONAL_TEST,
    LAYOUT_V2_TEST,
    "an_answer_the_wire_refuses_reaches_the_client_as_a_may_have_acted_refusal",
    "an_unencodable_answer_says_the_call_may_have_acted",
];

/// Resize's v2 takes its share as an exact decimal and refuses one it could
/// not store as sent.
pub const RESIZE_PROOF: &[&str] = &[
    EVERY_OPTIONAL_TEST,
    "a_v2_resize_answers_the_share_it_stored_and_refuses_one_it_cannot",
];

/// The layout-tab calls have one version and are not called by the v2 test.
pub const LAYOUT_TAB_PROOF: &[&str] = &[EVERY_OPTIONAL_TEST];

/// `layout.pane.set_bar_spec` has a v2, which the every-optional-row test
/// drives; the v2 test predates it and does not call it.
pub const BAR_SPEC_PROOF: &[&str] = &[EVERY_OPTIONAL_TEST];
/// How a client reconciles an interrupted call that rearranges the cockpit.
///
/// `retry_matrix` joins every family's rows into one table; a row belongs
/// here, beside the capability it reconciles.
pub const READBACKS: &[Readback] = &[
    READBACK,
    snapshot(
        "layout.focus.set",
        Optional,
        workspace::SCOPE_ID,
        "tabs[].panes[].focused",
        "the pane at the address asked for is the focused one, per pane since two context charts share a side; the flag is reported for the active tab only, and a collapsed column reports the flow pane, so reconcile a background or collapsed tab once it is shown",
        LAYOUT_PROOF,
    ).replays_stateful(),
    snapshot(
        "layout.pane.collapse",
        Optional,
        workspace::SCOPE_ID,
        "tabs[].context_collapsed",
        "the tab's context column reads collapsed",
        LAYOUT_COLLAPSE_PROOF,
    ).replays_stateful(),
    snapshot(
        "layout.pane.expand",
        Optional,
        workspace::SCOPE_ID,
        "tabs[].context_collapsed",
        "the tab's context column no longer reads collapsed",
        LAYOUT_PROOF,
    ).replays_stateful(),
    snapshot(
        FLOW_COLLAPSE_CAPABILITY_ID,
        Optional,
        workspace::SCOPE_ID,
        "tabs[].flow_collapsed",
        "the tab's flow pane reads collapsed",
        LAYOUT_PROOF,
    ).replays_stateful(),
    snapshot(
        FLOW_EXPAND_CAPABILITY_ID,
        Optional,
        workspace::SCOPE_ID,
        "tabs[].flow_collapsed",
        "the tab's flow pane no longer reads collapsed",
        LAYOUT_PROOF,
    ).replays_stateful(),
    snapshot(
        "layout.pane.move",
        Optional,
        workspace::SCOPE_ID,
        "tabs[].panes[].pane_id",
        "the moved pane's `pane_id` is listed at the address asked for",
        LAYOUT_PROOF,
    ).replays_stateful(),
    snapshot(
        "layout.pane.resize",
        Optional,
        workspace::SCOPE_ID,
        "tabs[].split_fraction",
        "the tab's split is the share asked for",
        RESIZE_PROOF,
    ).replays_stateful(),
    snapshot(
        "layout.pane.set_interval",
        Optional,
        chart::SCOPE_ID,
        "panes[].bar_spec",
        "the pane's bar spec is the interval asked for; it is the spec the bars were built with, which follows a new interval within two frames on the active tab and when a background tab is next shown, so read until it settles",
        LAYOUT_PROOF,
    ).replays_stateful(),
    snapshot(
        "layout.pane.set_bar_spec",
        Optional,
        chart::SCOPE_ID,
        "panes[].bar_spec",
        "the pane's bar spec is the rule asked for; it is the spec the bars were built with, which follows the call once the pane is re-cut, so read until it settles",
        BAR_SPEC_PROOF,
    ).replays_stateful(),
    snapshot(
        "layout.preset.apply",
        Optional,
        workspace::SCOPE_ID,
        "tabs[].layout",
        "the tab's layout is the preset asked for",
        LAYOUT_PROOF,
    ).replays_stateful(),
    snapshot(
        "layout.tab.create",
        Optional,
        workspace::SCOPE_ID,
        "layouts[].name",
        "one more layout than the pre-call reading listed",
        &[EVERY_OPTIONAL_TEST, UNKNOWN_OUTCOME_TEST],
    ).replays_stateful(),
    snapshot(
        "layout.tab.rename",
        Optional,
        workspace::SCOPE_ID,
        "layouts[].name",
        "the layout carries the name asked for",
        LAYOUT_TAB_PROOF,
    ).replays_stateful(),
    snapshot(
        "layout.tab.switch",
        Optional,
        workspace::SCOPE_ID,
        "tabs[].panes[].layout_id",
        "the pane the call named (the active tab's focused pane unless `tab_id`/`pane` say otherwise) carries the layout asked for",
        LAYOUT_TAB_PROOF,
    ).replays_stateful(),
    snapshot(
        OPEN_STRIP_CAPABILITY_ID,
        Optional,
        quantick_control_wire::scene::CONTROLS_SCOPE_ID,
        "controls[].selected",
        "the focused pane's layout_strip control is listed and selected",
        LAYOUT_TAB_PROOF,
    ).replays(1, Expect::Moves, "{}"),
];

/// UI behaviours this module performs; joined into the matrix by the manifest's `ui: BEHAVIOURS`.
pub const BEHAVIOURS: &[UiBehaviour] = &[
    UiBehaviour {
        id: "chart.bars.set_spec",
        title: "Change what one bar is — kind and size",
        reach: "each pane header's bars control, typing a number over the chart",
        keys: &[(
            Source::Authored,
            "the bar-kind and size controls are pane header widgets, not entries in an action enum",
        )],
        mapping: Mapping::Capabilities(&["layout.pane.set_bar_spec", "layout.pane.set_interval"]),
    },
    UiBehaviour {
        id: "layout.context.collapse",
        title: "Put the context charts away, or bring them back",
        reach: "window menu, Ctrl+0",
        keys: &[(Source::Hotkey, "COLLAPSE_CONTEXT_SHORTCUT")],
        mapping: Mapping::Capabilities(&["layout.pane.collapse", "layout.pane.expand"]),
    },
    UiBehaviour {
        id: "layout.flow.collapse",
        title: "Put the flow chart away, or bring it back",
        reach: "drag the vertical canvas divider toward the right edge or drag its rail left",
        keys: &[(Source::Authored, "the right-side canvas rail and divider")],
        mapping: Mapping::Capabilities(&["layout.flow.collapse", "layout.flow.expand"]),
    },
    UiBehaviour {
        id: "layout.pane.focus",
        title: "Make another chart the focused one",
        reach: "click anywhere on a chart",
        keys: &[(
            Source::Authored,
            "a click anywhere on a pane; the focus follows it without a named control",
        )],
        mapping: Mapping::Capabilities(&["layout.focus.set"]),
    },
    UiBehaviour {
        id: "layout.pane.move",
        title: "Move a context chart up or down the column",
        reach: "window menu, Workspace, Move chart, and the drag the menu entry exists to replace",
        keys: &[(Source::MenuEntry, "Move chart")],
        mapping: Mapping::Capabilities(&["layout.pane.move"]),
    },
    UiBehaviour {
        id: "layout.pane.resize",
        title: "Resize columns or adjacent context charts",
        reach: "drag the horizontal or vertical divider between two charts",
        keys: &[(Source::Authored, "a drag on the divider between two panes")],
        mapping: Mapping::Capabilities(&["layout.pane.resize", "layout.pane.resize_pair"]),
    },
    UiBehaviour {
        id: "layout.preset.apply",
        title: "Switch the canvas to another arrangement",
        reach: "the capsule's layout popover (arrows, Enter, Ctrl+Z back), window menu, Workspace, Layout, Ctrl+Shift+1 … Ctrl+Shift+9",
        keys: &[
            (Source::ToolbarAction, "SetLayout"),
            (Source::ToolbarAction, "ToggleLayoutPopover"),
            (Source::LayoutPreset, "flow"),
            (Source::LayoutPreset, "time+flow"),
            (Source::LayoutPreset, "time+time+flow"),
            (Source::LayoutPreset, "stack2+flow"),
            (Source::LayoutPreset, "stack3+flow"),
            (Source::LayoutPreset, "grid4+flow"),
            (Source::LayoutPreset, "flow-over-time"),
            (Source::LayoutPreset, "flow-over-2time"),
            (Source::LayoutPreset, "time"),
            (Source::LayoutPreset, "charts-2"),
            (Source::LayoutPreset, "charts-3"),
            (Source::LayoutPreset, "charts-4"),
            (Source::LayoutPreset, "charts-5"),
            (Source::LayoutPreset, "charts-6"),
            (Source::LayoutPreset, "charts-7"),
            (Source::LayoutPreset, "charts-8"),
            (Source::Hotkey, "LAYOUT_PRESET_KEYS"),
            (Source::MenuEntry, "Layout"),
        ],
        mapping: Mapping::Capabilities(&[
            "layout.preset.apply",
            "canvas.layout.pick",
            "canvas.layout.picker",
        ]),
    },
    UiBehaviour {
        id: "layout.strip.open",
        title: "Open the layout strip over a chart",
        reach: "the layout label at the chart's foot, Alt+0",
        keys: &[(Source::Hotkey, "LAYOUT_STRIP_SHORTCUT")],
        mapping: Mapping::Capabilities(&[OPEN_STRIP_CAPABILITY_ID]),
    },
    UiBehaviour {
        id: "layout.tab.create",
        title: "Add a layout tab",
        reach: "layout strip +, window menu, Workspace, Layouts",
        keys: &[
            (Source::StripAction, "Create"),
            (Source::MenuEntry, "New layout"),
        ],
        mapping: Mapping::Capabilities(&["layout.tab.create"]),
    },
    UiBehaviour {
        id: "layout.tab.delete",
        title: "Delete a layout tab",
        reach: "layout strip context menu, window menu, Workspace, Layouts",
        keys: &[
            (Source::StripAction, "Delete"),
            (Source::MenuEntry, "Delete layout"),
        ],
        mapping: Mapping::Excluded {
            class: quantick_operability::ExclusionClass::UiOnlyByDecision,
            reason: "`crates/control-handlers/src/layout.rs` states it: `layout.tab.delete` is \
             deliberately not registered, because deleting a layout destroys its indicator set and every \
             drawing under it and no effect policy in the control contract allows a \
             destructive capability yet. The trader deletes from the strip or the window menu",
        },
    },
    UiBehaviour {
        id: "layout.tab.rename",
        title: "Rename a layout tab",
        reach: "layout strip double-click, window menu, Workspace, Layouts",
        keys: &[
            (Source::StripAction, "BeginRename"),
            (Source::StripAction, "CommitRename"),
            (Source::MenuEntry, "Rename layout…"),
        ],
        mapping: Mapping::Capabilities(&["layout.tab.rename"]),
    },
    UiBehaviour {
        id: "layout.tab.rename.cancel",
        title: "Abandon a rename in progress",
        reach: "Escape, or clicking away from the strip's rename box",
        keys: &[(Source::StripAction, "CancelRename")],
        mapping: Mapping::Excluded {
            class: quantick_operability::ExclusionClass::UiOnlyByDecision,
            reason: "`layout.tab.rename` is atomic: a caller sends the new name or sends nothing, so \
             there is no half-finished rename for it to abandon. The begin/cancel pair is the \
             in-place editor's own state and has no remote counterpart by construction",
        },
    },
    UiBehaviour {
        id: "layout.tab.switch",
        title: "Show another layout on the focused chart",
        reach: "layout strip, window menu, Workspace, Layouts, Alt+1 … Alt+9",
        keys: &[(Source::StripAction, "Switch")],
        mapping: Mapping::Capabilities(&["layout.tab.switch"]),
    },
];

#[cfg(test)]
#[path = "layout_tests.rs"]
mod layout_tests;
