//! Painting the canvas: the pane grid, the shared gestures over it, and the
//! chrome a frame borrows to draw one.
//!
//! Laying the area out for however many panes the layout asks for, running
//! each visible pane through it, and the interactions that belong to the
//! canvas rather than to any one pane — a gesture routed to the pane the
//! pointer is over, the marks one pane paints on another's behalf, the focus
//! rule, the collapsed rail and the divider between the columns.

use crate::surfaces::drawing_chrome::DrawingChromeExt as _;
use eframe::egui;
use quantick_chart::geometry::PixelRect;
use quantick_chart::pane_header::{CapsuleSide, HeaderIntent, PaneIdentity};
use quantick_chart_interaction::pane_ask::PaneAsk;
use quantick_chart_interaction::pane_focus::{
    AimFacts, DrawnPanes, Pass, PressFacts, aim, pin_after, press_focus,
};
use quantick_engine::bar_selection::BarInputAvailability;
use quantick_layers::ChartLayer;
use quantick_session::pane_stack::StackPane;
use quantick_session::tab::layout::TabCanvas;
use quantick_workspace::canvas::{
    Beside, CanvasRect, Hand, PANE_MENU_BUTTON_PX, PaneSlot, Rail, RailHandle, RailStand,
    seat_slot, slot_seat,
};
use smallvec::SmallVec;

use crate::canvas_layout::{self, MAX_CANVAS_PANES, MAX_CONTEXT_PANES};
use crate::floating_panes::{model_rect, screen_rect};
use crate::pane::{
    CANVAS_DIVIDER_HANDLE_PX, PaneChrome, PaneIndex, PaneSide, SharedInteraction, SharedPick,
    split_handle,
};
use crate::scene_painter::{self, EguiRect as _, boxed, flow_rect, premultiplied};
use crate::shell::Tab;
use crate::style::ChartStyle;
use crate::surfaces::Surfaces;
use crate::theme;
use quantick_chart::pane_bands::{split_flow_pane, split_pane_header};
use quantick_engine::civil::TzOffset;
use quantick_stores::config::FeedCapabilities;
use quantick_ui_model::pane_header::{Intent, scene::key_states};
use quantick_ui_model::{canvas_chrome_scene, layout_dialogs::handle_row};
use quantick_workspace::orderflow_panel::PanelControl;

pub(crate) mod tree;

/// Thickness of the accent frame marking the focused pane. Drawn only while
/// two or more panes are on screen: a lone pane is focused by definition. The
/// trader asked for it over the old 1 px header rule, which read as nothing
/// and left no way to tell which chart a click had activated.
pub(crate) const FOCUS_FRAME_PX: f32 = 2.0;

/// The context column the last frame drew, carved as the painter carves it;
/// `None` unless it stacks two or more of `time_panes` as they stand now.
pub(crate) fn context_stack_geometry<P: StackPane>(
    canvas: &TabCanvas,
    time_panes: &[P],
) -> Option<(egui::Rect, canvas_layout::RowAreas)> {
    let (column, heights) = canvas.context_column(time_panes)?;
    let column = crate::floating_panes::screen_rect(column);
    Some((column, canvas_layout::split_column(column, heights)))
}

use tree::{bar_inputs, draw_floating, draw_flow_band, draw_tree, draw_tree_seams, strip_name};

/// The window chrome a tab's canvas borrows for one frame. The tab completes
/// it with its own symbol to make the [`PaneChrome`] its panes read.
pub struct CanvasChrome<'a> {
    pub(crate) surfaces: &'a mut Surfaces,
    pub presets: &'a quantick_drawings::presets::PresetStore,
    /// See [`PaneChrome::begin_text_edit`].
    pub begin_text_edit: &'a mut bool,
    pub style: &'a ChartStyle,
    pub tz: TzOffset,
    /// What the running source can produce, for the layer menu's disabled
    /// entries. Resolved once by the app rather than per pane, per entry.
    pub capabilities: FeedCapabilities,
    /// Whether the source infers the aggressor side (see
    /// [`PaneChrome::side_inferred`]). Resolved once, like `capabilities`.
    pub side_inferred: bool,
    /// Whether the tab's market prints the forming bar's progress on its
    /// last-price tag. Resolved once, like `capabilities`.
    pub bar_progress: bool,
    /// The footprint layer's signal tunables (see [`PaneChrome::footprint`]).
    pub footprint: &'a mut quantick_stores::footprint_config::FootprintConfig,
    /// Where a pane's layer menu leaves the switches it does not own.
    pub settings: (
        &'a mut quantick_stores::market_settings::MarketSettingsStore,
        &'a mut quantick_layers::LayerActions,
    ),
    /// Which order-flow panel sections are open, per asset.
    pub panel_folds: &'a mut quantick_workspace::orderflow_panel::AssetFolds,
    /// Which drawings wear the alarm clock.
    pub alerts: &'a quantick_alerts::AlertBook,
    /// The kill switch's words, for a chart in its own OS window.
    pub kill: Option<String>,
}

/// How one frame of the canvas is carved up: which columns show, where the
/// divider and the collapsed rail sit. Measured once, before any pane draws,
/// and read by every stage after it.
struct CanvasFrame {
    area: egui::Rect,
    /// How many context charts are drawn this frame: the lower of what the
    /// layout asks for and what the tab has actually built.
    context_shown: usize,
    show_flow: bool,
    split: bool,
    /// The context column's rect, `None` when it is hidden or collapsed.
    time_area: Option<egui::Rect>,
    divider: Option<egui::Rect>,
    flow_band: egui::Rect,
    /// The context side and the flow side folded away.
    folded: [bool; 2],
    /// Laid out from the model's tree: no column divider, no rails.
    tree: bool,
}

/// What [`draw_canvas`] measured for [`draw_canvas_lines`].
pub(crate) struct CanvasLines {
    frame: CanvasFrame,
    context_dividers: SmallVec<[egui::Rect; MAX_CONTEXT_PANES]>,
}

/// Where each visible pane draws this frame, after the context column has
/// spent its header strips.
#[derive(Default)]
struct PaneRects {
    /// Per context chart, top to bottom: the chart rect.
    context_charts: SmallVec<[Option<egui::Rect>; MAX_CONTEXT_PANES]>,
    context_dividers: SmallVec<[egui::Rect; MAX_CONTEXT_PANES]>,
    flow_chart: Option<egui::Rect>,
    /// Every drawn pane's whole band, header included: what the focus frame
    /// goes around.
    pane_bands: SmallVec<[(PaneSide, egui::Rect); MAX_CANVAS_PANES]>,
    /// The row of the flow pane's side headers, painted after its chart, and the
    /// bar inputs its bars control offers.
    flow_side_row: Option<(egui::Rect, BarInputAvailability)>,
    /// The panes this pass leaves alone, drawn by a pass of their own: the
    /// floating ones on the canvas's pass, every other on a floating one's.
    kept: SmallVec<[PaneIndex; MAX_CANVAS_PANES]>,
    /// A floating chart's own pass, after the canvas's made this frame's aim.
    solo: bool,
}

/// Lay the canvas out and run every visible pane through it (§11).
///
/// Single is one pane over the whole area — the same code path the split
/// takes, with one pane in it, so the default layout can never drift from
/// the split one.
pub(crate) fn draw_canvas(
    tab: &mut Tab,
    tab_id: u64,
    ui: &mut egui::Ui,
    area: egui::Rect,
    chrome: &mut CanvasChrome<'_>,
) -> Option<CanvasLines> {
    tab.ui.menus.drawn.clear();
    let monotonic_ms = (ui.input(|input| input.time).max(0.0) * 1_000.0) as u64;
    tab.update_tape_clock_at(monotonic_ms);
    // Undecorated Windows can report a small positive client area while
    // minimized. It is not chart geometry and must not become a saved split.
    if ui.input(|input| input.viewport().minimized.unwrap_or(false)) {
        return None;
    }
    if tab.core.connection.overlay_owns_canvas() {
        tab.canvas.last_canvas = model_rect(area);
        let plot = tab.lead_pane().plot_style(chrome.style, ui.ctx());
        let fill = crate::pane::background_color(&plot);
        let palette = theme::get(ui.ctx());
        let prim = canvas_chrome_scene::surface_fill(boxed(area), premultiplied(fill).into());
        scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &[prim], &palette);
        tab.panes_mut().for_each(|p| {
            p.frame.docked = false;
            p.frame.clear_empty();
        });
        return None;
    }
    let columns = tab.canvas.column_painted();
    tab.canvas.mirror_split(columns);
    let (frame, rects) = if columns {
        let frame = canvas_frame(tab, area);
        let rects = draw_context_column(tab, tab_id, ui, &frame, chrome);
        (frame, rects)
    } else {
        draw_tree(tab, tab_id, ui, area, chrome)
    };
    tab.ui.drawn_bands = rects.pane_bands.clone();

    // Which shared mark the pointer is over, on each pane, against the
    // other pane's store. Answered here because answering it needs both
    // panes at once, and the pane pass holds them one at a time.
    let picks = shared_picks(tab, ui);
    let edits = draw_panes(tab, tab_id, ui, chrome, &rects, &picks);
    tab.stack_mut().apply_shared_interactions(&edits);
    draw_floating(tab, tab_id, ui, chrome);

    // Drawings marked "show on all timeframes" cross here, after both panes
    // have drawn and cached their projections. It happens outside the
    // pane pass because each pane paints the *other* pane's marks, and
    // that needs both panes borrowed at once — immutably, which is also
    // the guarantee that a foreign mark can only be looked at.
    paint_shared_drawings(tab, ui.painter(), chrome.alerts);
    draw_layer_capsules(tab, ui, chrome, |side| !rects.kept.contains(&side.index()));
    draw_flow_sides(tab, ui, rects.flow_side_row, chrome);

    // A chart menu's object ask applies on the chart it was opened on.
    if let Some(pane) = chrome.surfaces.drawing_chrome.menu_target() {
        tab.aim_drawing_at(pane);
    }

    // The position HUD rides the pane that owns order entry (the focused
    // one). It draws here, after the pane pass, because its buttons need
    // the paper host mutably — inside the pass that borrow is pinned
    // behind the shared chrome.
    if let Some((rect, scale)) = tab.focused_pane().paper_hud_anchor() {
        crate::paper_hud::draw(ui.ctx(), rect.egui(), &mut tab.paper, &scale);
    }

    paint_focus_frame(tab, ui, &frame);
    Some(CanvasLines {
        frame,
        context_dividers: rects.context_dividers,
    })
}

/// Measure this frame's [`CanvasFrame`]. Neither column is drawn narrower
/// than a pane; the floor is for the drawing only, and the stored split stays
/// the trader's.
fn canvas_frame(tab: &mut Tab, area: egui::Rect) -> CanvasFrame {
    tab.canvas.last_canvas = model_rect(area);
    let canvas = &tab.canvas;
    let folds = canvas.folds();
    let (fraction, across) = (canvas.model.split_fraction, (area.left(), area.width()));
    let built = tab.time_panes.len();
    let at = canvas_layout::column_frame(canvas.model.layout, built, across, fraction, folds);
    let band = |(from, to)| egui::Rect::from_x_y_ranges(from..=to, area.y_range());
    CanvasFrame {
        area,
        context_shown: at.context_shown,
        show_flow: at.show_flow,
        split: at.split,
        time_area: at.time.map(band),
        divider: at.divider.map(band),
        flow_band: band(at.flow),
        folded: [at.context_folded, at.flow_folded],
        tree: false,
    }
}

/// The context column, carved into one band per chart it shows, top to
/// bottom. Each band spends its own header strip and hands back the
/// chart rect below it.
fn draw_context_column(
    tab: &mut Tab,
    tab_id: u64,
    ui: &mut egui::Ui,
    frame: &CanvasFrame,
    chrome: &mut CanvasChrome<'_>,
) -> PaneRects {
    let context_shown = frame.context_shown;
    let bar_inputs = bar_inputs(chrome);
    let mut rects = PaneRects::default();
    #[cfg(test)]
    tab.ui.context_dividers.clear();
    let shown = &tab.time_panes[..context_shown.min(tab.time_panes.len())];
    let column = frame.time_area.map(model_rect);
    quantick_session::tab::context_resize::show_stack(&mut tab.canvas.context_stack, column, shown);
    if let Some(column) = frame.time_area {
        // Focus before input, so the click that focuses a pane is also the
        // click that pane goes on to handle. Only a split has focus to
        // move: a single visible pane is the focused one by definition.
        tab.canvas.on_stack(|stack| stack.at_least(context_shown));
        let bands =
            canvas_layout::split_column(column, &tab.canvas.context_stack.heights[..context_shown]);
        rects
            .context_dividers
            .extend(bands.dividers.iter().copied());
        if frame.split {
            focus_from_pointer(tab, ui, &bands.panes[..context_shown], frame.flow_band);
        }
        // The slot's home with no flow pane: the first header standing.
        let mut job_slot = (!frame.show_flow)
            .then(|| tab.core.connection.slot(tab.core.session.history_note()))
            .flatten();
        for (slot, band) in bands.panes.iter().enumerate().take(context_shown) {
            if tab.canvas.context_stack.heights[slot].is_collapsed() {
                rects.context_charts.push(None);
                continue;
            }
            let (inputs, surfaces) = (
                (bar_inputs, job_slot.take()),
                (tab_id, &mut *chrome.surfaces),
            );
            let chart = draw_time_band(tab, ui, (slot, *band), inputs, surfaces, &mut rects);
            rects.context_charts.push(Some(chart));
        }
    }
    if frame.show_flow {
        draw_flow_band(tab, tab_id, ui, frame.flow_band, chrome, &mut rects);
    }
    rects
}

/// One context chart's band: its header spent, its chart rect handed back.
/// Both painters lay a band out through here.
fn draw_time_band(
    tab: &mut Tab,
    ui: &mut egui::Ui,
    (slot, band): (usize, egui::Rect),
    (bar_inputs, job_slot): (BarInputAvailability, Option<(String, bool)>),
    surfaces: (u64, &mut crate::surfaces::Surfaces),
    rects: &mut PaneRects,
) -> egui::Rect {
    rects.pane_bands.push((PaneSide::Time(slot), band));
    let height = theme::get(ui.ctx()).layout(crate::time_header::HEIGHT_PX);
    let areas = split_pane_header(flow_rect(band), height);
    let header = areas.header.egui();
    draw_time_header(tab, ui, slot, header, bar_inputs, job_slot, surfaces);
    areas.chart.egui()
}

/// Each time pane's capsule, docked in its header, and the tape's seam, after
/// the charts and their shared marks, so nothing strokes across them.
fn draw_layer_capsules(
    tab: &mut Tab,
    ui: &mut egui::Ui,
    chrome: &mut CanvasChrome<'_>,
    drawn: impl Fn(PaneSide) -> bool,
) {
    let mut focus = None;
    let now_ms = tab.core.now.wall_ms;
    let seam_words = tab.core.connection.seam_line(&tab.core.symbol, now_ms);
    let link = tab.core.connection.seam_link(now_ms);
    for (pane, side) in tab.panes_with_sides_mut() {
        if !drawn(side) {
            continue;
        }
        let sides = crate::pane::SideChrome {
            style: chrome.style,
            capabilities: chrome.capabilities,
            tz: chrome.tz,
            link,
            seam_words: seam_words.clone(),
        };
        let intent = pane.draw_capsules(
            ui,
            side,
            &sides,
            chrome.surfaces.pane_header.scoped(pane.id).0,
        );
        let intent = crate::pane_header::resolve(chrome.surfaces, pane.id, intent);
        if intent.focus {
            focus = Some(side);
        }
        if let Some(request) = intent.request {
            pane.apply_header_intent(request, chrome.settings.1);
        }
    }
    if let Some(side) = focus {
        tab.focus = side;
    }
}

/// The flow pane's band: its mark, its side switches and its strip, read and
/// changed here wherever focus sits.
fn draw_flow_header(
    tab: &mut Tab,
    tab_id: u64,
    ui: &mut egui::Ui,
    strip: egui::Rect,
    chrome: &mut CanvasChrome<'_>,
) {
    header_drag(tab, ui, strip, None);
    let chip = tab.core.connection.chip();
    let slot = tab.core.connection.slot(tab.core.session.history_note());
    let pane = &mut tab.flow_pane;
    let snapshot = quantick_ui_model::pane_header::Snapshot {
        identity: PaneIdentity::OrderFlow,
        bars: pane.spec.spec(),
        flow: pane.flow_header_state(),
        chip,
        slot,
        keys: (pane.orderflow.as_ref())
            .map(|tape| key_states(&tape.settings_panel))
            .unwrap_or_default(),
    };
    chrome
        .surfaces
        .pane_header
        .update_scoped(pane.id, Intent::Refresh(snapshot));
    chrome.surfaces.pane_header.scoped(pane.id).1.salt = pane.id;
    let ctx = ui.ctx().clone();
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(strip));
    let intent = crate::pane_header::draw(
        chrome.surfaces,
        pane.id,
        &mut crate::surfaces::ViewContext {
            ctx: &ctx,
            ui: Some(&mut child),
        },
    );
    pane.header_controls = chrome
        .surfaces
        .pane_header
        .scoped(pane.id)
        .1
        .painted
        .clone();
    let close = Intent::Request(HeaderIntent::SetKey(PanelControl::Help, false));
    let closed = crate::flow_help::show(ui, pane).then_some(close);
    let closed = crate::pane_header::resolve(chrome.surfaces, pane.id, closed);
    menu_button(
        tab,
        ui,
        strip,
        None,
        PaneButton::Menu(theme::get(ui.ctx()).flow_gear_ink()),
        (tab_id, chrome.surfaces),
    );
    apply_flow_intent(tab, intent, chrome);
    apply_flow_intent(tab, closed, chrome);
}

/// The flow pane's side headers: its own bars and indicators button, its layer
/// capsules and its tape window, split where this frame's chart split. A window
/// list whose selector did not draw, the row absent or not, is closed.
fn draw_flow_sides(
    tab: &mut Tab,
    ui: &mut egui::Ui,
    row: Option<(egui::Rect, BarInputAvailability)>,
    chrome: &mut CanvasChrome<'_>,
) {
    if let Some((row, inputs)) = row {
        let sides = crate::pane::SideRowChrome {
            style: chrome.style,
            capabilities: chrome.capabilities,
            tz: chrome.tz,
            inputs,
            rebuilding: (tab.loading).is_active(crate::loading::LoadingTask::BarRebuild),
            link: tab.core.connection.spoken_link(tab.core.now.wall_ms),
        };
        let pane = &mut tab.flow_pane;
        chrome
            .surfaces
            .pane_header
            .update_scoped(pane.id, Intent::RefreshFlow(pane.flow_header_state()));
        let (intent, indicators) = pane.draw_flow_sides(
            ui,
            row,
            &sides,
            chrome.surfaces.pane_header.scoped(pane.id).0,
        );
        let intent = crate::pane_header::resolve(chrome.surfaces, pane.id, intent);
        if indicators {
            pane.model.ask(PaneAsk::IndicatorPicker);
        }
        apply_flow_intent(tab, intent, chrome);
    }
    crate::pane_header::close_unseen_window_list(ui.ctx());
}

fn apply_flow_intent(
    tab: &mut Tab,
    effect: quantick_ui_model::pane_header::Effects,
    chrome: &mut CanvasChrome<'_>,
) {
    if effect.focus {
        tab.focus = PaneSide::Flow;
    }
    if let Some(request) = effect.request {
        tab.flow_pane
            .apply_header_intent(request, chrome.settings.1);
    }
}

/// Each context chart carries its own bars control (§11) and indicators
/// button, read and changed here wherever focus sits.
fn draw_time_header(
    tab: &mut Tab,
    ui: &mut egui::Ui,
    slot: usize,
    strip: egui::Rect,
    bar_inputs: BarInputAvailability,
    job_slot: Option<(String, bool)>,
    (tab_id, surfaces): (u64, &mut crate::surfaces::Surfaces),
) {
    header_drag(tab, ui, strip, Some(slot));
    let rebuilding = tab
        .loading
        .is_active(crate::loading::LoadingTask::BarRebuild);
    let job_slot = job_slot.as_ref().map(|(text, job)| crate::loading::Slot {
        job: *job,
        text,
        glyph: crate::loading::JOB_GLYPH,
    });
    // The capsule docks at the right end after the chart draws; the slot stands
    // left of it.
    let capsule_px = quantick_chart::flow_band::docked_reserve_px(CapsuleSide::Time);
    let reserve_px = capsule_px
        + PANE_MENU_BUTTON_PX
        + job_slot.as_ref().map_or(0.0, |slot| {
            crate::loading::slot_width(ui, slot) + quantick_chart::pane_header::GROUP_GAP_PX
        });
    let pane = &mut tab.time_panes[slot];
    let snapshot = quantick_ui_model::pane_header::Snapshot::time(pane.core.spec.spec());
    surfaces
        .pane_header
        .update_scoped(pane.core.id, Intent::Refresh(snapshot));
    let (model, _) = surfaces.pane_header.scoped(pane.core.id);
    let Some(header) = model.header.as_ref() else {
        return;
    };
    let spec = &mut pane.core.spec;
    pane.header_controls.clear();
    let indicators = crate::time_header::draw(ui, strip, pane.core.id, reserve_px, |ui| {
        crate::pane_header::bars_control(ui, header, pane.core.id, spec, bar_inputs, rebuilding)
    });
    if let Some(job_slot) = &job_slot {
        let right = strip.shrink2(crate::pane_header::CONTENT_PADDING).right()
            - capsule_px
            - PANE_MENU_BUTTON_PX;
        crate::loading::draw_slot(ui, right, strip, job_slot, None);
    }
    menu_button(
        tab,
        ui,
        strip,
        Some(slot),
        PaneButton::Menu(theme::get(ui.ctx()).text_muted()),
        (tab_id, surfaces),
    );
    if indicators {
        tab.time_panes[slot].model.ask(PaneAsk::IndicatorPicker);
    }
}

fn header_drag(tab: &mut Tab, ui: &egui::Ui, strip: egui::Rect, seat: Option<usize>) {
    let canvas = &mut tab.canvas;
    if let Some(slot) = seat_slot(&canvas.model.state, &mut canvas.model.seats, seat) {
        tab.ui.menus.header(ui, strip, slot, &canvas.model.state);
    }
}

/// A chart's ⋯ in an ink, or its pane's corner button: that pane's id and time row.
enum PaneButton {
    Menu(egui::Color32),
    Corner(u64, PixelRect),
}

/// `button` for the chart `seat` shows (`None`: the flow), while the canvas holds
/// it: the ⋯ at `strip`'s right end, or the corner button of the area `strip`.
fn menu_button(
    tab: &mut Tab,
    ui: &egui::Ui,
    strip: egui::Rect,
    seat: Option<usize>,
    button: PaneButton,
    (tab_id, surfaces): (u64, &mut crate::surfaces::Surfaces),
) {
    let canvas = &mut tab.canvas;
    if let Some(slot) = seat_slot(&canvas.model.state, &mut canvas.model.seats, seat) {
        surfaces.remove_chart.with_scoped_updates(
            tab_id,
            |_| {},
            |_, session| {
                let chart = (slot, &canvas.model.state);
                let menus = &mut tab.ui.menus;
                match button {
                    PaneButton::Corner(pane, time) => {
                        let at = (strip, pane, time);
                        crate::pane_menu::corner_button(ui, at, chart, menus, session);
                    }
                    PaneButton::Menu(ink) => {
                        crate::pane_menu::button(ui, strip, chart, menus, ink, session);
                    }
                }
            },
        );
    }
}

/// The pane pass: every visible pane handles its input and draws, time
/// panes first, then flow. Returns what each pane did to the *other*
/// panes' shared marks, for the caller to apply once nothing is borrowed.
fn draw_panes(
    tab: &mut Tab,
    tab_id: u64,
    ui: &mut egui::Ui,
    window: &mut CanvasChrome<'_>,
    rects: &PaneRects,
    picks: &[Option<SharedPick>],
) -> SmallVec<[(PaneIndex, SharedInteraction); MAX_CANVAS_PANES]> {
    let mut edits: SmallVec<[(PaneIndex, SharedInteraction); MAX_CANVAS_PANES]> = SmallVec::new();
    // Focus as an address, so the loop below compares like with like
    // however many panes it walks.
    let focused = tab.focused_side().index();
    let clock_ms = tab.tape().market_now_ms();
    let overlay_shown = tab.core.connection.overlay_shown();
    // Read the worker's current grid even when the flow pane is collapsed.
    tab.follow_market_footprint_group();
    let Tab {
        flow_pane,
        time_panes,
        paper,
        core:
            crate::strategy_anchors::TabCore {
                market: crate::strategy_anchors::TabMarket { strategies, .. },
                ..
            },
        link,
        ui: canvas_ui,
        focus,
        ..
    } = tab;
    // Cleared before the loop, set by whichever panes it actually walks: a
    // collapsed context column would otherwise keep the rect it last had,
    // and the overlay would paint off the visible canvas.
    let kept = |index: PaneIndex| rects.kept.contains(&index);
    let panes = std::iter::once(&mut *flow_pane).chain(time_panes.iter_mut());
    for (index, pane) in panes.enumerate().filter(|(index, _)| !kept(*index)) {
        (pane.frame.area, pane.frame.docked) = (None, false);
        let drawn = match index.checked_sub(1) {
            None => rects.flow_chart.is_some(),
            Some(slot) => rects.context_charts.get(slot).is_some_and(Option::is_some),
        };
        if !drawn {
            pane.clear_hidden();
        }
    }
    // Context panes carry addresses `1..`, the flow pane `0` — the order
    // `Tab::pane_at` uses, never the order they sit in.
    let addressed: SmallVec<[(PaneIndex, egui::Rect); MAX_CANVAS_PANES]> = rects
        .context_charts
        .iter()
        .enumerate()
        .filter_map(|(slot, chart)| chart.map(|chart| (slot + 1, chart)))
        .chain(rects.flow_chart.map(|chart| (0 as PaneIndex, chart)))
        .collect();
    let pointer = crate::pane::gesture_input::hand(ui, None)
        .at
        .map(egui::Pos2::from);
    let hovered = pointer.and_then(|at| addressed.iter().find(|(_, rect)| rect.contains(at)));
    let trading_pane = aim(AimFacts {
        hovered: hovered.map(|(side, _)| *side),
        dragging: paper.gesture_active(),
        pinned: canvas_ui.paper_drag_pane,
        focused,
        focus_kept: rects.kept.contains(&focused),
    });
    let (chart_style, alerts) = (window.style, window.alerts);
    let mut chrome = PaneChrome {
        market: window.settings.0,
        tab: tab_id,
        side: PaneSide::Flow,
        toolrail: &mut window.surfaces.toolrail,
        presets: window.presets,
        drawing_chrome: &mut window.surfaces.drawing_chrome,
        begin_text_edit: window.begin_text_edit,
        style: window.style,
        tz: window.tz,
        paper,
        strategies,
        paper_takes_input: false,
        paper_hud_here: false,
        shared_pick: None,
        shared: SharedInteraction::default(),
        feed_gaps: link.seams.gaps(),
        capabilities: window.capabilities,
        side_inferred: window.side_inferred,
        price_tag: quantick_chart::bar_progress::TagProgress {
            on: window.bar_progress,
            clock_ms,
        },
        footprint: window.footprint,
        layers: window.settings.1,
    };
    // The paper input pane first, then time panes, then flow. Every pane
    // takes the same two steps in the same order — which is what keeps
    // the split honest: the second pane cannot drift from the first, and
    // one pane is this same loop with one entry in it. The input pane
    // leads because it makes this frame's aim, which every later pane
    // paints whole or as its echo; an aim no pane remakes paints nowhere.
    if !rects.solo {
        chrome.paper.clear_cmd_preview();
    }
    let pane_styles: SmallVec<[_; MAX_CANVAS_PANES]> = time_panes
        .iter()
        .chain(std::iter::once(&*flow_pane))
        .map(|pane| (pane.id, pane.plot_style(chart_style, ui.ctx())))
        .collect();
    let context = time_panes
        .iter_mut()
        .zip(rects.context_charts.iter().copied())
        .enumerate()
        .filter_map(|(slot, (pane, chart))| chart.map(|chart| (pane, chart, slot + 1)));
    let flow = (rects.flow_chart).map(|chart| (&mut *flow_pane, chart, 0 as PaneIndex));
    let mut walk: SmallVec<[_; MAX_CANVAS_PANES]> = context.chain(flow).collect();
    walk.sort_by_key(|&(.., side)| side != trading_pane);
    for (pane, rect, side) in walk {
        pane.frame.docked = !rects.solo;
        chrome.side = PaneSide::from_index(side);
        chrome.paper_takes_input = side == trading_pane;
        // The HUD is one card and follows focus, so it does not flicker
        // from pane to pane as the hand crosses them.
        chrome.paper_hud_here = side == focused;
        chrome.shared_pick = picks.get(side).copied().flatten();
        chrome.shared = SharedInteraction::default();
        let Some((_, style)) = pane_styles.iter().find(|(id, _)| *id == pane.id) else {
            continue;
        };
        chrome.style = style;
        let asked = pane.model.asks.len();
        if !(overlay_shown && pane.slots() == 0) {
            pane.handle_navigation(ui, rect, &mut chrome);
        }
        pane.draw_chart(ui.painter(), rect, &mut chrome);
        if pane.layer_visible(ChartLayer::Drawings, style) {
            let marks = pane.hit_test();
            marks.paint_alarm_marks(ui.painter(), None, alerts);
        }
        // A settings window edits the focused chart, and this pane's menu
        // is the one the hand asked from.
        if pane.model.asks[asked..].contains(&PaneAsk::FootprintSettings) {
            *focus = PaneSide::from_index(side);
        }
        chrome.style = chart_style;
        // Whatever this pane did to the other's marks travels out of the
        // loop: the store it belongs to is the pane that is not borrowed
        // right now.
        if chrome.shared != SharedInteraction::default() {
            edits.push((side, chrome.shared));
        }
    }
    // A solo pass draws at most its own chart.
    let solo = Pass::Solo(addressed.first().map(|(side, _)| *side));
    let pass = if rects.solo { solo } else { Pass::Canvas };
    let dragging = paper.gesture_active();
    canvas_ui.paper_drag_pane = pin_after(canvas_ui.paper_drag_pane, trading_pane, dragging, pass);
    for side in (0..tab.pane_count()).filter(|side| !rects.kept.contains(side)) {
        let Some(pane) = tab.pane_at(side) else {
            continue;
        };
        let (frame, seat) = (&pane.frame, side.checked_sub(1));
        let time = frame.lane_time_strip.or(frame.time_strip);
        if let Some((area, time)) = frame.area.zip(time) {
            let button = PaneButton::Corner(pane.id, time);
            let at = (tab_id, &mut *window.surfaces);
            menu_button(tab, ui, area.egui(), seat, button, at);
        }
    }
    edits
}

/// A frame around the focused pane once another pane is on screen: the click
/// that activates a pane has to show which one it activated.
fn paint_focus_frame(tab: &Tab, ui: &egui::Ui, frame: &CanvasFrame) {
    if (frame.tree || frame.split)
        && let Some(band) = focus_band(tab)
    {
        let palette = theme::get(ui.ctx());
        let prim = canvas_chrome_scene::focus_frame(boxed(band), FOCUS_FRAME_PX);
        scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &[prim], &palette);
    }
}

/// The focused pane's band, once another pane is on screen.
fn focus_band(tab: &Tab) -> Option<egui::Rect> {
    let focused = tab.focused_side();
    let mut bands = tab.ui.drawn_bands.iter();
    let (_, band) = bands.find(|(side, _)| *side == focused)?;
    (tab.drawn_panes().count() > 1).then_some(*band)
}

/// The dividers and the handles of folded charts, over the panes and over the
/// layout strips, whose edge a handle stands on: called once both are drawn.
pub(crate) fn draw_canvas_lines(
    tab: &mut Tab,
    tab_id: u64,
    ui: &egui::Ui,
    lines: &CanvasLines,
    surfaces: &mut Surfaces,
) {
    let frame = &lines.frame;
    let area = frame.area;
    if frame.tree {
        draw_tree_seams(tab, tab_id, ui, area, surfaces);
    }
    let [context, flow] = frame.folded;
    if let Some(column) = frame.time_area {
        let stack = (column, &lines.context_dividers[..]);
        draw_context_dividers(tab, tab_id, ui, stack, surfaces);
        if let Some(divider) = frame.divider.filter(|_| !flow) {
            draw_canvas_divider(tab, tab_id, ui, divider, area);
        }
    }
    if context || flow {
        draw_side_rail(tab, tab_id, ui, area, surfaces, flow);
    }
    draw_restore_tab(tab, tab_id, ui, area);
    let drawn = (tab.ui.drawn_bands.iter()).any(|(side, _)| *side == PaneSide::Flow);
    if let Some(chart) = tab.flow_pane.frame.chart_rect.filter(|_| drawn) {
        crate::pane::lane_rail::lane_divider(&mut tab.flow_pane, ui, chart.egui(), true);
    }
}

/// The tab over a maximized chart: how many charts it hid, and the way back.
/// Its click asks for the same restore as a folded chart's handle.
fn draw_restore_tab(tab: &mut Tab, tab_id: u64, ui: &egui::Ui, canvas: egui::Rect) {
    let Some((slot, hidden)) = tab.canvas.state.hidden_by_maximize() else {
        return;
    };
    let handle = |lit| RailHandle::top_tab(model_rect(canvas), hidden, lit);
    let at = screen_rect(handle(false).rect);
    // Takes the drag too, so none reaches the header under it.
    let id = egui::Id::unique(("restore_tab", tab_id));
    let click = ui.interact(at, id, egui::Sense::click_and_drag());
    if click.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let prims = canvas_chrome_scene::fold_handle(handle(rail_hot(ui.painter(), &[at])), false);
    let palette = theme::get(ui.ctx());
    scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &prims, &palette);
    let words = format!("Restore the layout (hidden charts: {hidden})");
    (tab.ui.menus).publish_rail(Rail::control_id(slot), at, words.clone());
    if click.on_hover_text(words).clicked() {
        tab.ui.menus.opens.push(slot);
    }
}

/// What the pointer is over, on each pane, among the *other* pane's
/// shared marks.
///
/// Resolved with both panes in hand and before either is borrowed for its
/// input pass, which is the only moment a pane can be asked about marks it
/// does not hold. A press is over what it went down on, as the pane reads
/// it. An unsplit tab has no other pane to mirror.
fn shared_picks(tab: &Tab, ui: &egui::Ui) -> SmallVec<[Option<SharedPick>; MAX_CANVAS_PANES]> {
    let count = tab.pane_count();
    let mut picks = SmallVec::from_elem(None, count);
    if count < 2 {
        return picks;
    }
    let hand = crate::pane::gesture_input::hand(ui, None);
    let Some(position) = hand.pressed_at.or(hand.at).map(egui::Pos2::from) else {
        return picks;
    };

    for viewer in 0..count {
        let Some(pane) = tab.shared_viewer(viewer) else {
            continue;
        };
        // Only the pane the pointer is actually over is asked. Besides
        // saving the work, it is what stops a horizontal line — which
        // spans a whole chart — from reporting a hit on the pane beside
        // the one the pointer is in, at the same height.
        if !pane
            .frame
            .chart_area
            .is_some_and(|chart| chart.egui().contains(position))
        {
            continue;
        }
        // The mark may belong to any other pane. First owner in address
        // order wins, which is stable frame to frame: a pick that
        // depended on iteration luck would move an object between charts
        // between frames.
        for owner in tab.mirror_owners(viewer) {
            let Some(source) = tab.pane_at(owner) else {
                continue;
            };
            if let Some(hit) = pane.hit_test().shared_pick(&source.drawings, position) {
                picks[viewer] = Some(SharedPick::of(owner, &source.drawings, hit));
                break;
            }
        }
    }
    picks
}

/// Cross-pane drawings: each pane paints the shared marks of the other,
/// and those lent by layouts no pane of the tab holds. Scope stops here,
/// at the tab: the panes below hold one symbol on one feed, which is what
/// makes a price level mean the same thing on both.
fn paint_shared_drawings(tab: &Tab, painter: &egui::Painter, alerts: &quantick_alerts::AlertBook) {
    for viewer in 0..tab.pane_count() {
        let Some(pane) = tab.shared_viewer(viewer) else {
            continue;
        };
        let owners = tab.mirror_owners(viewer);
        let lent = (owners.filter_map(|owner| tab.pane_at(owner)))
            .map(|source| source.shared_source())
            .chain((pane.layout.drawing_scope_ready()).then(|| tab.core.lent_marks.source()));
        for source in lent {
            pane.hit_test().paint_shared_from(painter, source);
            // A chart off the canvas has its rectangle in another window.
            if pane.frame.docked {
                let marks = pane.hit_test();
                marks.paint_alarm_marks(painter, Some(source), alerts);
            }
        }
    }
}

/// Clicking a pane focuses it, as [`press_focus`] decides from the raw press.
fn focus_from_pointer(
    tab: &mut Tab,
    ui: &egui::Ui,
    context_bands: &[egui::Rect],
    flow_area: egui::Rect,
) {
    let pressed = ui.input(|input| {
        input
            .pointer
            .primary_pressed()
            .then(|| input.pointer.interact_pos())
            .flatten()
    });
    let Some(position) = pressed else { return };
    let palette = crate::theme::get(ui.ctx());
    let on_header = |band: &egui::Rect| {
        let height = palette.layout(crate::time_header::HEIGHT_PX);
        let header = split_pane_header(flow_rect(*band), height).header;
        header.egui().contains(position)
    };
    let on_flow_header = split_flow_pane(flow_rect(flow_area), palette.layout(1.0))
        .header
        .egui()
        .contains(position);
    let on_capsule = |pane: &crate::pane::ChartPane| {
        let mut capsules = pane.frame.capsules.iter().flatten();
        capsules.any(|capsule| capsule.egui().contains(position))
    };
    let heights = &tab.canvas.context_stack.heights;
    let facts = PressFacts {
        on_chrome: on_flow_header
            || context_bands.iter().any(on_header)
            || tab.panes().any(|(pane, _)| on_capsule(pane)),
        other_layer: ui.ctx().layer_id_at(position) != Some(ui.layer_id()),
        under: DrawnPanes::new(
            flow_area.contains(position),
            context_bands.iter().map(|band| band.contains(position)),
        ),
        open: DrawnPanes::new(
            !tab.canvas.folds().1,
            heights.iter().map(|height| !height.is_collapsed()),
        ),
    };
    if let Some(side) = press_focus(facts) {
        tab.focus = side;
    }
}

/// One folded side of the flow pane: its handle on the canvas's edge, and the
/// drag that opens it.
fn draw_side_rail(
    tab: &mut Tab,
    tab_id: u64,
    ui: &egui::Ui,
    canvas: egui::Rect,
    surfaces: &mut Surfaces,
    right: bool,
) {
    let rail = tab.canvas.state.side_rail(right, model_rect(canvas));
    let id = egui::Id::unique(("canvas_divider", tab_id));
    let drag = draw_rail(tab, tab_id, ui, (&rail, canvas), id, surfaces);
    let at = [0.0, canvas.width()][usize::from(right)];
    apply_canvas_drag(tab, &drag, at, canvas.width(), rail.at());
}

/// The handle of the folds on one line, over the panes, on `canvas`: its drag
/// is answered for the caller's seam under `id`, a click opens the one chart
/// behind it or lists them, and each keeps its restore in the scene.
pub(super) fn draw_rail(
    tab: &mut Tab,
    tab_id: u64,
    ui: &egui::Ui,
    (rail, canvas): (&Rail, egui::Rect),
    id: egui::Id,
    surfaces: &mut Surfaces,
) -> egui::Response {
    let stand = rail_stand(tab, ui.ctx(), rail, canvas);
    let rail = &stand.rail;
    let names = (rail.slots.iter())
        .filter_map(|slot| slot_name(tab, *slot))
        .collect();
    let names = tab.canvas.state.told_apart(&rail.slots, names);
    let words = rail.holds.words(&names);
    let press = screen_rect(rail.press(stand.area)).intersect(canvas);
    let drag = split_handle(ui, press, id);
    let click = ui.interact(press, id.with("open"), egui::Sense::click());
    if drag.hovered() || drag.dragged() || click.hovered() {
        let row = usize::from(!rail.flat);
        ui.ctx().set_cursor_icon(tree::CURSORS[row]);
    }
    let open = surfaces.remove_chart.scoped(tab_id).0.folds_open();
    let listed = open.is_some() && open == rail.slots.first().copied();
    let lit = listed || rail_hot(ui.painter(), &[press]);
    let at = paint_rail(ui.painter(), &stand, lit);
    let menus = &mut tab.ui.menus;
    for slot in &rail.slots {
        menus.publish_rail(Rail::control_id(*slot), at, words.clone());
    }
    let (click, drag) = if click.hovered() {
        (click.on_hover_text(words), drag)
    } else {
        (click, drag.on_hover_text(words))
    };
    if let ([slot], true) = (&rail.slots[..], click.clicked()) {
        menus.opens.push(*slot);
    } else if rail.slots.len() > 1 {
        let order = tab.canvas.state.reopening(&rail.slots);
        let rows: Vec<_> = rail.slots.iter().copied().zip(names).collect();
        surfaces.remove_chart.with_scoped_updates(
            tab_id,
            |_| {},
            |_, session| {
                crate::pane_menu::folds(
                    (&click, &drag),
                    (at, canvas),
                    &rows,
                    &order,
                    menus,
                    session,
                )
            },
        );
    }
    drag
}

/// Where on `canvas` the handle of `rail` stands among what this frame drew:
/// headers, price axes, layout strips, the focus frame, a closed Trail's handle.
pub(crate) fn rail_stand(
    tab: &Tab,
    ctx: &egui::Context,
    rail: &Rail,
    canvas: egui::Rect,
) -> RailStand {
    let mut beside = Beside {
        focus: focus_band(tab).map(model_rect),
        closed: closed_axes(tab).into_vec(),
        ..Beside::default()
    };
    for (side, band) in &tab.ui.drawn_bands {
        let pane = tab.pane(*side);
        if *side == PaneSide::Flow {
            beside.flow = Some(model_rect(*band));
        }
        let below = pane.frame.area.map_or(band.top(), |area| area.top);
        beside.taken.push(model_rect(band.with_max_y(below)));
        let lane = crate::pane::lane_rail::painted_rail(pane);
        (beside.taken).extend(lane.map(|(_, at)| model_rect(at.expand2(egui::vec2(0.0, 12.0)))));
        (beside.prices).extend(pane.frame.price_gutter.map(|at| model_rect(at.egui())));
        if pane.frame.docked {
            let end = crate::layout_strip::tabs_end(ctx, pane.id);
            let row = handle_row(scene_painter::pixel_rect(*band), pane.frame.time_strip);
            (beside.strips).push((model_rect(row.egui()), end.unwrap_or(band.left())));
        }
    }
    rail.stand(model_rect(canvas), &beside)
}

/// What the strip of the chart in `slot` calls it.
fn slot_name(tab: &mut Tab, slot: PaneSlot) -> Option<String> {
    let model = &mut tab.canvas.model;
    let seat = slot_seat(&model.state, &mut model.seats, slot)?;
    Some(strip_name(tab, seat.map_or(PaneSide::Flow, PaneSide::Time)))
}

/// The divider between the panes, as a resize handle.
///
/// Registered after both panes so it takes the drag that would otherwise
/// pan the chart behind its grab area, exactly as the live lane's own
/// divider does inside a pane.
fn draw_canvas_divider(
    tab: &mut Tab,
    tab_id: u64,
    ui: &egui::Ui,
    divider: egui::Rect,
    area: egui::Rect,
) {
    #[cfg(test)]
    {
        tab.ui.canvas_divider = Some(divider);
    }
    paint_divider(ui, divider, true);
    // Namespaced by tab for the same reason a pane namespaces its own ids
    // (see [`crate::pane`]): egui keeps drag state per id, so one shared
    // id would let a drag started on this tab's divider carry on into the
    // next tab's the moment Ctrl+Tab switches under a held button.
    let grab = divider.expand2(egui::vec2(CANVAS_DIVIDER_HANDLE_PX, 0.0));
    let id = egui::Id::unique(("canvas_divider", tab_id));
    let handle = split_handle(ui, grab, id);
    if handle.hovered() || handle.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        light_divider(ui, divider);
    }
    let line = divider.center().x;
    apply_canvas_drag(tab, &handle, line - area.left(), area.width(), line);
}

/// The line between two panes at `at`, where one is `shown`.
fn paint_divider(ui: &egui::Ui, at: egui::Rect, shown: bool) {
    if let Some(prim) = canvas_chrome_scene::divider(boxed(at), shown) {
        let palette = theme::get(ui.ctx());
        scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &[prim], &palette);
    }
}

/// Brightens the line of an upright split the hand is on or drags.
fn light_divider(ui: &egui::Ui, at: egui::Rect) {
    let line =
        canvas_chrome_scene::surface_fill(boxed(at), quantick_appearance::Token::Accent.into());
    let palette = theme::get(ui.ctx());
    scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &[line], &palette);
}

/// The strips of the docked panes' closed price axes, which a fold leaves to the hand.
fn closed_axes(tab: &Tab) -> SmallVec<[CanvasRect; MAX_CANVAS_PANES]> {
    let closed = |at: &egui::Rect| quantick_chart::price_tag::is_closed(flow_rect(*at));
    let docked = tab.panes().filter(|(pane, _)| pane.frame.docked);
    let gutters = docked.filter_map(|(pane, _)| Some(pane.frame.price_gutter?.egui()));
    gutters.filter(closed).map(model_rect).collect()
}

fn apply_canvas_drag(tab: &mut Tab, response: &egui::Response, at: f32, width: f32, line: f32) {
    let (canvas, hand) = (&mut tab.canvas, hand(response, true, line));
    let model = &mut canvas.model;
    let held = (&mut model.drag, &mut model.split_fraction);
    model.state.column_hand(held, hand, (at, width));
}

/// The horizontal dividers between context charts, and the handles of those
/// folded among them.
///
/// Each drag moves one boundary, so the chart above and the chart below
/// exchange height while every other boundary stays put. Registered after
/// the pane bodies so a resize wins over the chart pan beneath its handle.
fn draw_context_dividers(
    tab: &mut Tab,
    tab_id: u64,
    ui: &egui::Ui,
    (column, dividers): (egui::Rect, &[egui::Rect]),
    surfaces: &mut Surfaces,
) {
    #[cfg(test)]
    tab.ui.context_dividers.extend(dividers.iter().copied());
    let id = |tab: &Tab, index: usize| {
        let (upper, lower) = (tab.time_panes[index].id, tab.time_panes[index + 1].id);
        egui::Id::unique(("context_divider", tab_id, upper, lower))
    };
    let folded = |tab: &Tab, at: usize| tab.canvas.context_stack.heights[at].is_collapsed();
    let rails = tab.canvas.stack_rails(model_rect(column));
    for (index, divider) in dividers.iter().copied().enumerate() {
        if folded(tab, index) || folded(tab, index + 1) {
            continue;
        }
        paint_divider(ui, divider, true);
        let grab = divider.expand2(egui::vec2(0.0, CANVAS_DIVIDER_HANDLE_PX));
        let handle = (split_handle(ui, grab, id(tab, index)))
            .on_hover_text("drag to resize the context charts");
        if handle.hovered() || handle.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
        }
        move_context_divider(tab, tab_id, &handle, index, divider.center().y);
    }
    for (rail, index) in rails {
        paint_divider(ui, screen_rect(rail.line), rail.divides());
        let drag = draw_rail(tab, tab_id, ui, (&rail, column), id(tab, index), surfaces);
        move_context_divider(tab, tab_id, &drag, index, rail.at());
    }
}

/// The hand on the divider below context chart `index`, drawn at `at`.
fn move_context_divider(tab: &mut Tab, tab_id: u64, r: &egui::Response, index: usize, at: f32) {
    let hand = hand(r, false, at);
    if let Some((index, wanted_y)) = tab.canvas.on_stack(|stack| stack.hand(index, hand, at)) {
        let _ = tab.canvas.resize_context_pair(
            tab_id,
            quantick_workspace::canvas_layout::ResizeContextPair {
                upper_pane_id: tab.time_panes[index].id,
                lower_pane_id: tab.time_panes[index + 1].id,
                wanted_y,
            },
            quantick_control::envelope::ActorKind::HumanUi,
            &tab.time_panes,
        );
    }
}

/// The hand on `r` this frame, along x (`row`) or y, over the line at `line`.
pub(super) fn hand(r: &egui::Response, row: bool, line: f32) -> Hand {
    let along = |at: egui::Vec2| [at.y, at.x][usize::from(row)];
    let origin = r.ctx.input(|input| input.pointer.press_origin());
    Hand {
        grab: origin.map_or(0.0, |at| along(at.to_vec2()) - line),
        ..Hand::of(
            [r.drag_started(), r.dragged(), r.drag_stopped()],
            along(r.drag_delta()),
        )
    }
}

use crate::pane::lane_rail::{paint_rail, rail_hot};
