//! The `scene.controls` walk: which controls a capture lists, in which order,
//! under which owner, with which reason codes, and where the ceiling cuts.
//!
//! The window is read through [`SceneSource`], which lends plain rows — ids,
//! labels, flags, capabilities and [`ScreenRect`]s — region by region through
//! `visit_*` calls, so a capture builds nothing beyond the list it answers
//! with. Every decision about those rows is made here; the window keeps only
//! the reads of what it painted. The wire contract and the reasons behind its
//! shape are [`quantick_control_wire::scene`]'s.

use crate::feed_status::{FeedChip, FeedStatusView, feed_status_scene};
use quantick_chart::pane_header::HeaderControl;
use quantick_chart_interaction::{pane::PaneSide, quick_range::Action, tool_rail::RailControl};
use quantick_control::{
    annotation::PaneSideDto,
    id::{ModuleId, SnapshotScopeId},
    limits::CONTROL_SCENE_MAX_CONTROLS,
    registry::ModuleDescriptor,
    wire::{
        AvailabilitySnapshot, SCREEN_DECIMAL_PLACES, WireU64, available, bounds_not_recorded,
        canonical_f32, unavailable,
    },
};
use quantick_control_host::projection::{ProjectionRegistry, ProjectionRegistryError};
use quantick_control_wire::scene::SceneRow;
use quantick_control_wire::scene::{
    ActiveSurfaceDto, CONTROLS_SCOPE_ID, DOCK_OWNER_ID, MODULE_ID, QUICK_RANGE_OWNER_ID,
    SCHEMA_VERSION, SceneBoundsSnapshot, SceneControlSnapshot, SceneOwnerKindDto,
    SceneOwnerSnapshot, SceneParts, SceneRoleDto, SceneSnapshot, TAB_STRIP_OWNER_ID,
    TOOL_RAIL_OWNER_ID, pane_canvas_control_id, pane_header_controls, tab_control_id,
};
use quantick_control_wire::settings_sections::{SettingsSection, SettingsShown};
use quantick_orderflow::{LaneSide, LaneView};
use quantick_paper::route::{Sheet, dock_title};
use quantick_sources::recovery::Recovery;
use quantick_stores::candle_settings::ChartSettingsTab;
use quantick_workspace::dock::{DockTab, TicketSection, TicketSections};

/// A painted rectangle in window coordinates, in logical points, as the
/// window recorded it: not normalised, so a degenerate layout can lend a
/// negative width, and not checked, so it can lend `NaN`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScreenRect {
    pub min_x: f32,
    pub min_y: f32,
    pub width: f32,
    pub height: f32,
}

/// A control a surface published as it drew it.
#[derive(Clone, Copy, Debug)]
pub struct DrawnRow<'a> {
    pub id: &'a str,
    pub label: &'a str,
    pub description: Option<&'a str>,
    pub selected: bool,
    /// The capability that does what pressing it does.
    pub capability: Option<&'static str>,
    pub rect: ScreenRect,
}

/// One chart canvas the active layout shows, in drawing order.
#[derive(Clone, Copy, Debug)]
pub struct PaneRow {
    pub pane_id: u64,
    pub side: PaneSide,
    /// What a flow pane shows; `None` where the pane has no flow header.
    pub shown: Option<LaneView>,
    /// Where it was drawn; `None` before its first frame.
    pub rect: Option<ScreenRect>,
}

/// One button of the temporary range's action bar, as drawn.
#[derive(Clone, Copy, Debug)]
pub struct QuickRangeRow {
    pub action: Action,
    /// The call a press makes, when it does not merely arm a placement.
    pub capability_id: &'static str,
    pub unavailable_reason: Option<&'static str>,
    pub rect: ScreenRect,
}

/// One entry of the active tab's header walk, in painted order: the tab's
/// drawn menus, then per pane its header controls and its lane rail.
#[derive(Clone, Copy, Debug)]
pub enum HeaderRow<'a> {
    Menu(DrawnRow<'a>),
    /// A header control, already resolved to the row its glyph paints.
    Control {
        pane_id: u64,
        control: HeaderControl,
        row: SceneRow,
        rect: ScreenRect,
    },
    /// The lane rail a flow pane painted, folding `closed` when pressed.
    LaneRail {
        pane_id: u64,
        closed: LaneSide,
        rect: ScreenRect,
    },
}

/// One open chart of the presented window, in strip order.
#[derive(Clone, Debug)]
pub struct StripRow<'a> {
    pub tab_id: u64,
    /// The string the chip paints.
    pub label: &'a str,
    /// Where the strip drew it; `None` where no strip recorded one.
    pub rect: Option<ScreenRect>,
    /// The words its face spoke beside the label, while drawn.
    pub description: Option<String>,
}

/// The title strip as it was last drawn.
#[derive(Clone, Copy, Debug, Default)]
pub struct TitleBar {
    /// Home is the surface on screen.
    pub home_shown: bool,
    pub maximized: bool,
    pub minimized: bool,
    pub kebab_pressed: bool,
    pub home: Option<ScreenRect>,
    pub add: Option<ScreenRect>,
    pub overflow: Option<ScreenRect>,
}

/// The right-hand dock, while it is on screen.
#[derive(Clone, Copy, Debug)]
pub struct DockLend<'a> {
    pub open: Option<DockTab>,
    pub alerts_open: bool,
    /// Which of the Trading panel's rows are open.
    pub ticket: TicketSections,
    /// The Trading panel's route block, which names the Trading tab.
    pub route: Option<&'a Sheet>,
}

/// Where the feed's offline chip and the tape cell's Reconnect were painted.
#[derive(Clone, Copy, Debug, Default)]
pub struct FeedDrawn {
    pub chip: Option<ScreenRect>,
    pub reconnect: Option<ScreenRect>,
}

/// What the feed's corner shows this frame, read only while it is drawn.
#[derive(Clone, Copy, Debug)]
pub struct FeedLend<'a> {
    /// The status word the chip paints.
    pub word: &'a str,
    pub roll: Option<Result<&'a str, &'a str>>,
    pub primary: Recovery,
    pub popup_open: bool,
    pub offered: bool,
}

/// The window as the scene walk reads it: what it painted, never a decision.
pub trait SceneSource {
    /// The scene pinned for an in-flight native capture, answered as is.
    fn captured(&self) -> Option<&SceneSnapshot>;
    /// The native window presented.
    fn window_id(&self) -> u64;
    fn active_tab_id(&self) -> u64;
    /// The side the keyboard drives on the active tab.
    fn focused_side(&self) -> PaneSide;
    /// `None` while no title strip recorded a frame.
    fn title_bar(&self) -> Option<TitleBar>;
    /// The title strip's window controls by registered id, as drawn.
    fn visit_title_controls(&self, visit: &mut dyn FnMut(&'static str, ScreenRect));
    fn visit_panes(&self, visit: &mut dyn FnMut(PaneRow));
    /// The context stack's dividers: `(upper pane, lower pane, rect)`.
    fn visit_dividers(&self, visit: &mut dyn FnMut(u64, u64, ScreenRect));
    fn visit_quick_range(&self, visit: &mut dyn FnMut(QuickRangeRow));
    fn visit_pane_headers(&self, visit: &mut dyn FnMut(HeaderRow<'_>));
    /// The toolbar's list door, capsule and open layout popover.
    fn visit_toolbar(&self, visit: &mut dyn FnMut(DrawnRow<'_>));
    /// The workspace cell menu's rows in view.
    fn visit_cell_menu(&self, visit: &mut dyn FnMut(SceneParts<'_>, ScreenRect));
    /// What the drawing rail painted; nothing while it is folded.
    fn visit_rail(&self, visit: &mut dyn FnMut(&RailControl));
    /// The magnet's state, where the rail paints its button.
    fn magnet(&self) -> Option<bool>;
    /// `None` while the dock is hidden.
    fn dock(&self) -> Option<DockLend<'_>>;
    /// What Settings and the chart settings show, each while it is up.
    fn settings_shown(&self) -> SettingsShown;
    fn feed_drawn(&self) -> FeedDrawn;
    /// Read only when [`Self::feed_drawn`] drew something.
    fn feed_status(&self) -> FeedLend<'_>;
    /// The presented window's tabs in strip order, until `visit` says stop.
    fn visit_strip(&self, visit: &mut dyn FnMut(StripRow<'_>) -> bool);
}

/// Dock the `scene` module and its `scene.controls` scope, read through
/// `scene`.
pub fn register<H: ?Sized + 'static>(
    registry: &mut ProjectionRegistry<H>,
    scene: fn(&H) -> SceneSnapshot,
) -> Result<(), ProjectionRegistryError> {
    let module_id = crate::ids::registry_id(ModuleId::new(MODULE_ID))?;
    registry.register_module(
        ModuleDescriptor {
            id: module_id.clone(),
            title: "Scene".to_owned(),
            description: "What is on screen, as named controls rather than pixels.".to_owned(),
        },
        scene,
    )?;
    registry.register_scope(
        crate::ids::registry_id(SnapshotScopeId::new(CONTROLS_SCOPE_ID))?,
        module_id,
        SCHEMA_VERSION,
        "Visible controls",
        "Every control on screen with a frame-stable ID, its owner, whether it is selected, and the coded reason when it cannot be operated.",
        // A chip's label is the market it is open on and a layer's reason is
        // what the live source publishes, so this scope carries the same
        // `observe.market` payload `workspace.summary` and `interaction.cursor`
        // do, and the same `observe.workspace` list of open charts. Named here
        // too: a trader who withholds one of those scopes withholds it
        // everywhere, or the narrower grant is worth nothing.
        &[
            "observe",
            "observe.attention",
            "observe.workspace",
            "observe.market",
        ],
        move |host, _| scene(host),
    )
}

/// The identifier of one button on the drawing rail.
///
/// The rail draws from three registries and they share no namespace: a tool
/// and a family may carry the same registered name (`brush` and `measure` do
/// today), and a starred tool is painted a second time in the pinned section
/// beside its slot in the run. The kind is part of the identifier so one name
/// cannot mean the family flyout on a wide window and the tool itself on a
/// narrow one.
fn rail_control_id(control: &RailControl) -> String {
    format!(
        "{TOOL_RAIL_OWNER_ID}.{}.{}",
        control.kind.registry(),
        control.id
    )
}

/// The identifier of one tab on the dock's strip.
fn dock_tab_control_id(tab: DockTab) -> String {
    format!("{DOCK_OWNER_ID}.tab.{}", tab.id())
}

/// What is on screen, walked region by region.
pub fn scene_snapshot<S: SceneSource + ?Sized>(source: &S) -> SceneSnapshot {
    if let Some(scene) = source.captured() {
        return scene.clone();
    }
    let active_id = source.active_tab_id();
    let focused_side = source.focused_side();
    let title = source.title_bar();
    let mut controls = Vec::new();

    // The chart canvases go first, and deliberately: they are what the cursor
    // resolves to, and the cap below cuts from the end. A workspace large
    // enough to truncate must not be one where `interaction.cursor` answers
    // with a control ID this scope no longer contains.
    //
    // While Home is up none of them is on screen, so none is listed.
    let active_chip = title.map_or(Some(active_id), |title| {
        (!title.home_shown).then_some(active_id)
    });
    let home = active_chip.is_none();
    let mut focused_pane_id = None;
    if !home {
        focused_pane_id = push_panes(&mut controls, source, active_id, focused_side);
        push_context_dividers(&mut controls, source, active_id);
        push_quick_range(&mut controls, source);
        push_pane_headers(&mut controls, source, active_id);
    }
    push_toolbar(&mut controls, source);
    push_tool_rail(&mut controls, source);
    push_dock(&mut controls, source);
    push_settings(&mut controls, source);
    // With the other fixed-size regions, ahead of the strip. At most four
    // entries, and worth keeping if a workspace ever reaches the ceiling: the
    // word is the one control on screen with no capability behind it.
    push_feed_status(&mut controls, source);
    // Bounded like every other projection, and honest about it. Every registry
    // behind the scene is fixed-size except the trader's own tab strip, which
    // is why the strip is walked last and why it is the one walk told when to
    // stop. Cutting a finished list would still have built it: an implausible
    // number of open charts must cost a truncated answer, not an unbounded
    // allocation on the application thread.
    let strip_complete = push_tab_strip(&mut controls, source, title.is_some(), active_chip);
    if let Some(title) = title {
        push_title_bar(&mut controls, source, title);
    }

    let coverage = if !strip_complete || controls.len() > CONTROL_SCENE_MAX_CONTROLS {
        controls.truncate(CONTROL_SCENE_MAX_CONTROLS);
        unavailable("control_count_exceeded_the_scene_limit")
    } else {
        // Never `available()`. A region in `covered_regions` was *walked*,
        // not exhausted: a pane header contributes its view, layers and sizes with
        // bounds and its bars and indicators calls without, the toolbar its quick
        // range and not its SOURCE, HISTORY or TRADE groups, the rail its tools
        // and not its trailing cluster. The title strip contributes visible chips
        // and window controls, but not an open overflow popup's entries.
        // Reporting completeness here would tell a client the controls this
        // walk does not reach are not on screen, which is the one lie the
        // module cannot tolerate.
        unavailable("only_the_named_group_of_each_covered_region_is_enumerated")
    };

    SceneSnapshot {
        window_id: Some(WireU64::new(source.window_id())),
        active_tab_id: WireU64::new(active_id),
        active_surface: if home {
            ActiveSurfaceDto::Home
        } else {
            ActiveSurfaceDto::Market
        },
        // From the walk, not from the tab's focus. The two disagree for the
        // frame between a tab asking for the time layout and its time pane
        // being built: `focused_side` falls back to the flow pane while the
        // layout shows no flow pane at all, so naming a focused pane there
        // would name a canvas this capture does not list.
        focused_pane_id: focused_pane_id.map(WireU64::new),
        focused_pane_side: match focused_side {
            PaneSide::Flow => PaneSideDto::Flow,
            PaneSide::Time(_) => PaneSideDto::Time,
        },
        controls,
        covered_regions: COVERED_REGIONS.to_vec(),
        coverage,
    }
}

/// The regions [`scene_snapshot`] walks, in the order it walks them.
///
/// The list a capture publishes as its own bound. Adding a region here without
/// adding the walk that fills it would be the one lie this module cannot
/// tolerate, so the two live one above the other.
const COVERED_REGIONS: [SceneOwnerKindDto; 6] = [
    SceneOwnerKindDto::Tab,
    SceneOwnerKindDto::Toolbar,
    SceneOwnerKindDto::ToolRail,
    SceneOwnerKindDto::Dock,
    SceneOwnerKindDto::FeedStatus,
    SceneOwnerKindDto::TabStrip,
];

/// The owner every fixed toolbar control names.
const TOOLBAR_OWNER_ID: &str = "toolbar";

fn owner(kind: SceneOwnerKindDto, id: &str) -> SceneOwnerSnapshot {
    SceneOwnerSnapshot {
        kind,
        id: id.to_owned(),
    }
}

/// A control listed with no rectangle, because none is recorded for it.
fn unbounded(
    control_id: String,
    label: &str,
    role: SceneRoleDto,
    owner: SceneOwnerSnapshot,
    selected: bool,
    capability_id: Option<&str>,
) -> SceneControlSnapshot {
    SceneControlSnapshot {
        control_id,
        label: label.to_owned(),
        description: None,
        role,
        owner,
        selected,
        availability: available(),
        bounds: None,
        bounds_availability: bounds_not_recorded(),
        capability_id: capability_id.map(str::to_owned),
    }
}

/// The bounds' own availability, refused with `not_reportable` when the
/// rectangle carries no wire number.
fn bounds_reported(bounds: &Bounds, not_reportable: &str) -> AvailabilitySnapshot {
    match bounds {
        Bounds::Rect(_) => available(),
        _ => unavailable(not_reportable),
    }
}

/// The toolbar's list door, capsule and open layout popover, as drawn.
fn push_toolbar<S: SceneSource + ?Sized>(controls: &mut Vec<SceneControlSnapshot>, source: &S) {
    source.visit_toolbar(&mut |row| {
        controls.push(drawn(
            row,
            owner(SceneOwnerKindDto::Toolbar, TOOLBAR_OWNER_ID),
        ));
    });
    source.visit_cell_menu(&mut |parts, rect| {
        controls.push(parts.control(TOOLBAR_OWNER_ID, rect_bounds(rect).into_snapshot()));
    });
}

/// A control a surface published as it drew it, under `owner`.
fn drawn(control: DrawnRow<'_>, owner: SceneOwnerSnapshot) -> SceneControlSnapshot {
    let bounds = rect_bounds(control.rect);
    SceneControlSnapshot {
        control_id: control.id.to_owned(),
        label: control.label.to_owned(),
        description: control.description.map(str::to_owned),
        role: SceneRoleDto::Action,
        owner,
        selected: control.selected,
        availability: available(),
        bounds_availability: bounds_reported(&bounds, "the_control_rectangle_is_not_reportable"),
        bounds: bounds.into_snapshot(),
        capability_id: control.capability.map(str::to_owned),
    }
}

/// The contextual drawing actions visible after a temporary range settles.
fn push_quick_range<S: SceneSource + ?Sized>(controls: &mut Vec<SceneControlSnapshot>, source: &S) {
    source.visit_quick_range(&mut |control| {
        let bounds = rect_bounds(control.rect);
        // A button that only arms a placement is a tool, not a call: the
        // trader's next click finishes it, so no capability is what pressing
        // it does.
        let arms = control.action.arms_placement();
        controls.push(SceneControlSnapshot {
            control_id: control.action.control_id().to_owned(),
            label: control.action.label().to_owned(),
            description: None,
            role: if arms {
                SceneRoleDto::Tool
            } else {
                SceneRoleDto::Action
            },
            // A contextual toolbar over the chart. Reusing the region kind is
            // also schema-compatible for existing scene clients; the owner ID
            // distinguishes it from the fixed toolbar above the canvas.
            owner: owner(SceneOwnerKindDto::Toolbar, QUICK_RANGE_OWNER_ID),
            selected: false,
            availability: control
                .unavailable_reason
                .map_or_else(available, unavailable),
            bounds_availability: bounds_reported(
                &bounds,
                "the_actions_rectangle_is_not_a_reportable_number",
            ),
            bounds: bounds.into_snapshot(),
            capability_id: (!arms).then(|| control.capability_id.to_owned()),
        });
    });
}

/// Stable pair IDs are shared with the pointer handle and the resize request.
fn push_context_dividers<S: SceneSource + ?Sized>(
    controls: &mut Vec<SceneControlSnapshot>,
    source: &S,
    tab_id: u64,
) {
    source.visit_dividers(&mut |upper, lower, rect| {
        let bounds = rect_bounds(rect);
        controls.push(SceneControlSnapshot {
            control_id: format!("tab.{tab_id}.context_divider.{upper}.{lower}"),
            label: format!("Resize context panes {upper} and {lower}"),
            description: None,
            role: SceneRoleDto::Action,
            owner: owner(SceneOwnerKindDto::Tab, &tab_control_id(tab_id)),
            selected: false,
            availability: available(),
            bounds_availability: bounds_reported(
                &bounds,
                "the_divider_rectangle_is_not_reportable",
            ),
            bounds: bounds.into_snapshot(),
            capability_id: Some(crate::layout::RESIZE_PAIR_CAPABILITY_ID.to_owned()),
        });
    });
}

/// The open charts, in strip order, up to the scene's ceiling.
///
/// Answers whether every open chart fitted. The last walk, and the only one
/// the trader can grow, so this is where the ceiling is enforced rather than
/// applied to a list that has already been built. Where a strip was drawn, a
/// tab it did not draw is not on screen and is not listed.
fn push_tab_strip<S: SceneSource + ?Sized>(
    controls: &mut Vec<SceneControlSnapshot>,
    source: &S,
    strip_drawn: bool,
    selected_id: Option<u64>,
) -> bool {
    let mut complete = true;
    source.visit_strip(&mut |row| {
        if strip_drawn && row.rect.is_none() {
            return true;
        }
        if controls.len() >= CONTROL_SCENE_MAX_CONTROLS {
            complete = false;
            return false;
        }
        controls.push(SceneControlSnapshot {
            control_id: tab_control_id(row.tab_id),
            // The string the chip paints, not one assembled here: an
            // assistant that named a tab something the trader cannot see
            // would be describing a different screen.
            label: row.label.to_owned(),
            description: row.description,
            role: SceneRoleDto::Tab,
            owner: owner(SceneOwnerKindDto::TabStrip, TAB_STRIP_OWNER_ID),
            selected: selected_id == Some(row.tab_id),
            availability: available(),
            bounds: row.rect.and_then(|rect| rect_bounds(rect).into_snapshot()),
            bounds_availability: row.rect.map_or_else(bounds_not_recorded, |_| available()),
            capability_id: None,
        });
        true
    });
    complete
}

/// The title strip's window controls, then its Home, new-market and overflow
/// buttons, each where it was drawn.
#[expect(
    clippy::unreachable,
    reason = "the title strip only publishes registered controls"
)]
fn push_title_bar<S: SceneSource + ?Sized>(
    controls: &mut Vec<SceneControlSnapshot>,
    source: &S,
    title: TitleBar,
) {
    use quantick_control_wire::window_menu::{AGENT_PILL_CONTROL, KEBAB_CONTROL};
    let mut push = |id: &str, label: &str, rect: ScreenRect, capability: Option<&str>| {
        controls.push(SceneControlSnapshot {
            control_id: format!("tab_strip.{id}"),
            label: label.to_owned(),
            description: None,
            role: SceneRoleDto::Action,
            owner: owner(SceneOwnerKindDto::TabStrip, TAB_STRIP_OWNER_ID),
            selected: (id == "maximize" && title.maximized)
                || (id == "minimize" && title.minimized)
                || (id == "home" && title.home_shown)
                || (id == KEBAB_CONTROL && title.kebab_pressed),
            availability: available(),
            bounds: rect_bounds(rect).into_snapshot(),
            bounds_availability: available(),
            capability_id: capability.map(str::to_owned),
        });
    };
    source.visit_title_controls(&mut |id, rect| {
        let label = match id {
            "drag" => "Move window (native OS gesture)",
            "minimize" => "Minimize window",
            "maximize" if title.maximized => "Restore window",
            "maximize" => "Maximize window",
            "close" => "Close window",
            KEBAB_CONTROL => "Window menu",
            AGENT_PILL_CONTROL => "Local agent access",
            _ => unreachable!("the title strip publishes registered controls"),
        };
        let capability = matches!(id, "minimize" | "maximize")
            .then_some(quantick_control_wire::native_window::WINDOW_STATE_CAPABILITY_ID);
        push(id, label, rect, capability);
    });
    let home = Some(quantick_control_wire::home_tab::HOME_SHOW_CAPABILITY_ID);
    for (id, label, rect, capability) in [
        ("home", "Home", title.home, home),
        ("new", "Open another market", title.add, None),
        ("overflow", "All markets", title.overflow, None),
    ] {
        if let Some(rect) = rect {
            push(id, label, rect, capability);
        }
    }
}

/// Every pane's header line and capsules, as painted: a side too narrow for its
/// capsule, a glyph the data blocks or a clipped one is not listed. The tab
/// owns them, as it owns its panes; the control's own id, `pane.<id>.header.*`,
/// says which pane.
fn push_pane_headers<S: SceneSource + ?Sized>(
    controls: &mut Vec<SceneControlSnapshot>,
    source: &S,
    tab_id: u64,
) {
    let tab_owner = tab_control_id(tab_id);
    source.visit_pane_headers(&mut |entry| match entry {
        HeaderRow::Menu(row) => {
            controls.push(drawn(row, owner(SceneOwnerKindDto::Tab, &tab_owner)));
        }
        HeaderRow::Control {
            pane_id,
            control,
            row: (label, role, selected, blocked, capability, description),
            rect,
        } => {
            let bounds = rect_bounds(rect);
            controls.push(SceneControlSnapshot {
                control_id: format!("pane.{pane_id}.header.{}", control.id_in_header()),
                label: label.to_owned(),
                description: description.map(str::to_owned),
                role,
                owner: owner(SceneOwnerKindDto::Tab, &tab_owner),
                selected,
                // The very gate the glyph reads, in its coded rendering: one
                // condition, two audiences, no chance of drift.
                availability: blocked.map_or_else(available, unavailable),
                bounds_availability: bounds_reported(
                    &bounds,
                    "the_control_is_off_screen_or_its_rectangle_unreportable",
                ),
                bounds: bounds.into_snapshot(),
                capability_id: Some(capability.to_owned()),
            });
        }
        HeaderRow::LaneRail {
            pane_id,
            closed,
            rect,
        } => {
            let bounds = rect_bounds(rect);
            controls.push(SceneControlSnapshot {
                control_id: format!("pane.{pane_id}.lane_rail"),
                label: quantick_chart::pane_header::rail_word(closed).to_owned(),
                description: None,
                role: SceneRoleDto::Action,
                owner: owner(SceneOwnerKindDto::Tab, &tab_owner),
                selected: false,
                availability: available(),
                bounds_availability: bounds_reported(
                    &bounds,
                    "the_rail_is_off_screen_or_its_rectangle_unreportable",
                ),
                bounds: bounds.into_snapshot(),
                capability_id: Some(
                    quantick_control_wire::tape_fold::TAPE_FOLD_CAPABILITY_ID.to_owned(),
                ),
            });
        }
    });
}

/// The drawing tool rail, as painted.
///
/// A folded rail lends nothing: the scene reports what the trader can see, and
/// the keyboard shortcuts that still arm a tool are not controls. What the
/// rail lends is what it *painted*, folded through the same slots the draw
/// folds through and cut by the stage and the band window the draw recorded,
/// never the registry behind its family flyouts.
fn push_tool_rail<S: SceneSource + ?Sized>(controls: &mut Vec<SceneControlSnapshot>, source: &S) {
    let rail = || owner(SceneOwnerKindDto::ToolRail, TOOL_RAIL_OWNER_ID);
    source.visit_rail(&mut |control| {
        controls.push(unbounded(
            rail_control_id(control),
            control.label,
            SceneRoleDto::Tool,
            rail(),
            control.armed,
            None,
        ));
    });
    // The magnet's own button, where the rail draws one; the snapshot's
    // `analysis.drawings` reads its state whether or not it is on screen.
    if let Some(on) = source.magnet() {
        controls.push(unbounded(
            format!("{TOOL_RAIL_OWNER_ID}.toggle.magnet"),
            "Snap anchors to OHLC",
            SceneRoleDto::Toggle,
            rail(),
            on,
            Some(quantick_control_wire::drawing_magnet::DRAWING_MAGNET_CAPABILITY_ID),
        ));
    }
}

/// The dock's tab strip, when the dock is on screen.
fn push_dock<S: SceneSource + ?Sized>(controls: &mut Vec<SceneControlSnapshot>, source: &S) {
    let Some(dock) = source.dock() else {
        return;
    };
    let dock_owner = || owner(SceneOwnerKindDto::Dock, DOCK_OWNER_ID);
    controls.push(unbounded(
        quantick_control_wire::alerts::RAIL_CONTROL.to_owned(),
        "Alerts",
        SceneRoleDto::Tab,
        dock_owner(),
        dock.alerts_open,
        Some(quantick_control_wire::alerts::OPEN),
    ));
    for tab in DockTab::ALL {
        controls.push(unbounded(
            dock_tab_control_id(tab),
            dock_title(tab, dock.route),
            SceneRoleDto::Tab,
            dock_owner(),
            dock.open == Some(tab),
            None,
        ));
    }
    if dock.open != Some(DockTab::Trading) {
        return;
    }
    for section in TicketSection::ALL {
        controls.push(unbounded(
            format!("{DOCK_OWNER_ID}.section.{}", section.id()),
            section.title(),
            SceneRoleDto::Toggle,
            dock_owner(),
            dock.ticket.is_open(section),
            Some(quantick_control_wire::window_surface::DOCK_TAB_OPEN_CAPABILITY_ID),
        ));
    }
}

/// A chart settings tab's control in the scene.
const fn chart_settings_tab_control_id(tab: ChartSettingsTab) -> &'static str {
    match tab {
        ChartSettingsTab::Candles => "chart_settings.tab.candles",
        ChartSettingsTab::Footprint => "chart_settings.tab.footprint",
    }
}

/// The Settings window's sections and the chart settings window's tabs, each
/// while it is up; the one on screen is selected. `settings.open` operates all
/// but Agent access, which only the trader opens.
fn push_settings<S: SceneSource + ?Sized>(controls: &mut Vec<SceneControlSnapshot>, source: &S) {
    let shown = source.settings_shown();
    if let Some(on) = shown.chart_tab {
        for tab in ChartSettingsTab::ALL {
            controls.push(unbounded(
                chart_settings_tab_control_id(tab).to_owned(),
                tab.title(),
                SceneRoleDto::Tab,
                owner(SceneOwnerKindDto::TabStrip, "chart_settings"),
                on == tab,
                Some(quantick_control_wire::chart_settings::CHART_SETTINGS_CAPABILITY_ID),
            ));
        }
    }
    let Some(shown) = shown.section else {
        return;
    };
    for section in SettingsSection::ALL {
        controls.push(unbounded(
            section.control_id().to_owned(),
            section.title(),
            SceneRoleDto::Tab,
            // The published kinds are closed; Settings opens from the strip.
            owner(SceneOwnerKindDto::TabStrip, "settings"),
            shown == section,
            (section != SettingsSection::AgentAccess)
                .then_some(crate::settings::SETTINGS_OPEN_CAPABILITY_ID),
        ));
    }
}

/// The status word, while it is the recovery popup's door.
///
/// Unlike every other region here, this one is usually empty, so an operator
/// reading a capture with no `feed_status` control has been told the feed is
/// healthy. The recovery controls name the capability that operates them, which
/// is the whole reason `capability_id` exists.
fn push_feed_status<S: SceneSource + ?Sized>(controls: &mut Vec<SceneControlSnapshot>, source: &S) {
    // The tape cell's Reconnect stands alone, with no chip, on a late link.
    let drawn = source.feed_drawn();
    if drawn.chip.is_none() && drawn.reconnect.is_none() {
        return;
    }
    let reported = |rect: ScreenRect| rect_bounds(rect).into_snapshot();
    let (chip, reconnect) = (
        drawn.chip.and_then(reported),
        drawn.reconnect.and_then(reported),
    );
    let lend = source.feed_status();
    // All inside the popup, in the order it paints them. Outside it, the
    // one-click act standing on screen: the overlay's or the status bar's.
    let view = FeedStatusView {
        roll: lend.roll,
        primary: lend.primary,
        popup_open: lend.popup_open,
        offered: lend.offered,
        chip: drawn.chip.map(|_| FeedChip {
            word: lend.word,
            bounds: chip.as_ref(),
        }),
        reconnect_drawn: reconnect.as_ref(),
    };
    controls.extend(feed_status_scene(view));
}

/// The chart canvases of the active tab, and each one's header line calls.
///
/// These are the one place the scene has real bounds: a pane records the
/// rectangle it drew into as part of drawing it, so reporting it costs a read.
/// A flow pane whose view carries no bars paints no header line, so none is
/// listed for it.
fn push_panes<S: SceneSource + ?Sized>(
    controls: &mut Vec<SceneControlSnapshot>,
    source: &S,
    tab_id: u64,
    focused: PaneSide,
) -> Option<u64> {
    let mut focused_pane_id = None;
    source.visit_panes(&mut |pane| {
        if pane.side == focused {
            focused_pane_id = Some(pane.pane_id);
        }
        let bounds = pane.rect.map_or(Bounds::NotDrawn, rect_bounds);
        let title = pane.side.title();
        controls.push(SceneControlSnapshot {
            control_id: pane_canvas_control_id(pane.pane_id),
            label: format!("{title} chart"),
            description: None,
            role: SceneRoleDto::Canvas,
            owner: owner(SceneOwnerKindDto::Tab, &tab_control_id(tab_id)),
            selected: pane.side == focused,
            availability: available(),
            bounds_availability: match &bounds {
                Bounds::Rect(_) => available(),
                Bounds::NotDrawn => unavailable("the_pane_has_not_been_drawn_yet"),
                Bounds::NotReportable => {
                    unavailable("the_panes_rectangle_is_not_a_reportable_number")
                }
            },
            bounds: bounds.into_snapshot(),
            capability_id: None,
        });
        if pane.side != PaneSide::Flow || quantick_chart::flow_band::row_carries_bars(pane.shown) {
            let header = pane_header_controls(
                pane.pane_id,
                &title,
                tab_control_id(tab_id),
                bounds_not_recorded(),
            );
            controls.extend(header);
        }
    });
    focused_pane_id
}

/// Why a control has no rectangle, kept apart from *having* one so the two
/// reasons never borrow each other's words: a pane drawn into a degenerate
/// layout was drawn, and telling a polling client it was not would leave it
/// waiting for a state that has already arrived.
///
/// The second reason is "not reportable", not "not finite": a coordinate can
/// also be a perfectly finite number that no decimal on this wire can carry,
/// and a client branching on a code that named non-finiteness would be told
/// something false about it.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Bounds {
    Rect(SceneBoundsSnapshot),
    NotDrawn,
    NotReportable,
}

impl Bounds {
    fn into_snapshot(self) -> Option<SceneBoundsSnapshot> {
        match self {
            Self::Rect(bounds) => Some(bounds),
            Self::NotDrawn | Self::NotReportable => None,
        }
    }
}

/// One recorded rectangle, in the units and with the refusals this scope
/// promises.
fn rect_bounds(rect: ScreenRect) -> Bounds {
    // The window does not normalise, so a degenerate layout can hand back a
    // rectangle whose corners are the wrong way round. A negative width is a
    // number a client would happily halve to find a centre, landing outside
    // the canvas; refused with the reason instead. `NaN` fails both tests.
    if !(rect.width >= 0.0 && rect.height >= 0.0) {
        return Bounds::NotReportable;
    }
    let point = |value: f32| canonical_f32(value, SCREEN_DECIMAL_PLACES);
    match (
        point(rect.min_x),
        point(rect.min_y),
        point(rect.width),
        point(rect.height),
    ) {
        (Some(x_pt), Some(y_pt), Some(width_pt), Some(height_pt)) => {
            Bounds::Rect(SceneBoundsSnapshot {
                x_pt,
                y_pt,
                width_pt,
                height_pt,
            })
        }
        _ => Bounds::NotReportable,
    }
}

#[cfg(test)]
#[path = "scene_tests.rs"]
mod scene_tests;
