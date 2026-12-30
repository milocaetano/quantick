//! The chart pane itself: what one pane owns between frames. The passes that read it live in the
//! siblings (`draw_chart`, `frame`, `gestures`), so this file is state and accessors, not drawing.

use crate::surfaces::drawing_chrome::DrawingChromeExt as _;
use crate::toolrail::ToolRailExt as _;
use eframe::egui;

use quantick_chart::flow_band::{flow_sides, gutter_strip_px, side_headers, side_parts};
use quantick_chart::pane_header::{
    BubbleSample, Capsule, CapsuleSide, FlowHeaderState, HeaderIntent, LayerGlyph, LayerToggle,
};
use quantick_chart::side_label::SideLabel;
use quantick_control_handlers::bubble_scale::BubbleScalePane;
use quantick_engine::bar_selection::BarInputAvailability;
use quantick_layers::{ChartLayer, LayerActions, LayerFacts};
use quantick_orderflow::LaneSide;
use quantick_session::pane_layers::PaneLayerRead;
use quantick_session::pane_stack::{DrawnChart, TabPane};
use std::collections::BTreeMap;

use crate::bands;
use crate::chart::PriceScale;
use crate::drawings::{self, Drawings};
use crate::orderflow_view::OrderflowView;
use crate::pane_header::draw_docked_capsule;
use crate::plot_area::{PlotAreas, plot_split_with_metrics};
use crate::scene_painter::{EguiRect, flow_rect, pixel_rect};
use crate::state::BarConfiguration;
use crate::style::ChartStyle;
use crate::toolrail::Tool;
use quantick_chart::geometry::PixelRect;
use quantick_chart::indicator_views::PaneSizing;
use quantick_engine::bar_registry::definitions::TIME;
use quantick_feed::worker_threads::OsThreads;
use quantick_stores::config::FeedCapabilities;

use super::context_menu::ContextPress;
use super::menus::{PaneMenuHosts, PaneMenuIntent};
use super::*;
use quantick_ui_model::pane_menu::PaneMenuRead;
use quantick_ui_model::pane_menu_apply::{
    MenuPane, MenuWindow, PaneMenuWrite, apply_header, apply_menu, menu_read,
};

#[cfg(test)]
impl ChartPane {
    pub(crate) fn install_layer_probe(&mut self) {
        render_registry::probe::install(self);
    }
}

/// One chart pane. See the module docs for what does and does not live here.
pub struct ChartPane {
    /// The series, the workers, the view model, the bar rule and the marks:
    /// everything a pane holds that no draw reads to measure.
    pub core: PaneCore,
    pub(super) layer_renderers: &'static render_registry::RenderRegistry,
    /// What the last draw measured, for the passes that are not the draw — see [`PaneFrame`].
    pub frame: PaneFrame,
    /// The controls the pane's header line and capsules painted last, for the scene.
    pub header_controls: crate::pane_header::PaintedControls,
    // The price-axis levels this frame's drawings declare: per-frame, reused as a container, and
    // gathered before the axis labels itself, which stands aside where one of these lands.
    pub(super) price_axis_levels: Vec<PriceAxisLevel>,
    /// The price band's label, shared into every carve instead of cloned.
    pub(super) price_band_label: std::sync::Arc<str>,
    // Pointer position over the plot this frame, for the crosshair.
    pub hover_pos: Option<quantick_drawings::Px>,

    /// Where the position HUD anchors this frame: the chart rect and price scale, cached by the
    /// draw while the paper layer is painted on the pane that owns order entry. The HUD draws in
    /// `tab.rs`, where the paper host is mutably reachable outside the chrome's shared borrow.
    pub(super) paper_hud_anchor: Option<(PixelRect, PriceScale)>,
    /// What the right-click that opened the layer menu resolved — see [`PaneContextMenu`].
    pub context_menu: PaneContextMenu,
}

/// The headless pane on this window's threads, hearing its order-flow view.
pub type PaneCore = quantick_session::pane_core::PaneCore<OsThreads, OrderflowView>;

impl std::ops::Deref for ChartPane {
    type Target = PaneCore;
    fn deref(&self) -> &PaneCore {
        &self.core
    }
}
impl std::ops::DerefMut for ChartPane {
    fn deref_mut(&mut self) -> &mut PaneCore {
        &mut self.core
    }
}
impl quantick_session::pane_stack::StackPane for ChartPane {
    type Threads = OsThreads;
    type Flow = OrderflowView;
    fn core(&self) -> &PaneCore {
        &self.core
    }
    fn core_mut(&mut self) -> &mut PaneCore {
        &mut self.core
    }
}

impl TabPane for ChartPane {
    fn flow(id: u64, spec: impl Into<BarConfiguration>, symbol: String) -> Self {
        Self::new(id, spec.into(), Some(OrderflowView::new(symbol)))
    }
    fn time(id: u64, interval_ms: i64) -> Self {
        Self::new(id, TIME.of(interval_ms.max(1)), None)
    }
    fn reset_series_with(&mut self, keep_readings: bool) {
        self.core.reset_series_with(keep_readings);
        self.frame.auto_range = None;
        self.hover_pos = None;
    }
    fn visible_slots(&self) -> Option<(usize, usize)> {
        let chart = self.frame.chart_area?;
        let width = self.frame.candles_right.unwrap_or(chart.right) - chart.left;
        let view = self.shown_viewport();
        Some(view.visible_range(width.max(0.0), self.slots()))
    }
    fn drawn_area(&self) -> Option<PixelRect> {
        self.frame.area
    }
    fn drawn_chart(&self) -> Option<DrawnChart> {
        Some(DrawnChart {
            area: self.frame.chart_area?,
            candles_right: self.frame.candles_right,
        })
    }
    fn auto_range(&self) -> Option<(f64, f64)> {
        self.frame.auto_range
    }
    fn forget_lane_divider(&mut self) {
        self.frame.lane_divider_x = None;
        self.frame.sides = Default::default();
    }
    fn sync_price_axis_mode(&mut self) {
        if self.core.refit_on_axis_mode() {
            self.frame.auto_range = None;
        }
    }
    /// A time axis back where it opened: the candles' spacing, or the tape's
    /// window onto its setting. The strip's double-click and the named call
    /// both land here; `false`, and nothing moves, on a pane without that axis.
    fn reset_time_axis(&mut self, tape: bool) -> bool {
        if !self.has_time_axis(tape) {
            return false;
        }
        match self.orderflow.as_mut().filter(|_| tape) {
            Some(orderflow) => orderflow.reset_live_lane_window(),
            None => self.model.viewport.reset_zoom(),
        }
        true
    }
    /// The last carve's collapse; warming refuses only the hand, as a call
    /// brings its own values.
    fn carved_band_refusal(&self, band: &quantick_drawings::DrawingBand) -> Option<&'static str> {
        let carved = self.frame.bands.iter().find(|carved| carved.key == *band);
        (carved.and_then(|carved| carved.refusal) == Some(bands::COLLAPSED_BAND_REFUSAL))
            .then_some(bands::COLLAPSED_BAND_REFUSAL)
    }
    fn apply_layer_states(&mut self, states: &BTreeMap<ChartLayer, bool>) {
        quantick_layers::apply_states(&mut self.layer_write(), states);
    }
    fn inherit_layer_states(&mut self, from: &Self, style: &ChartStyle) {
        let states = from.layer_read().states(style);
        quantick_layers::inherit_states(&mut self.layer_write(), &states);
    }
}

impl ChartPane {
    /// The jump-to-live chip this pane offers on the candles' published time strip. On a
    /// tape-only pane the stored view waits unseen, so there is no way back to offer.
    pub(super) fn shown_live_chip(&self) -> Option<egui::Rect> {
        if self.tape_modes().0 {
            return None;
        }
        super::lane_rail::live_chip(self, self.frame.time_strip?.egui())
    }

    pub(crate) fn menu_write(&mut self) -> PaneMenuWrite<'_, OrderflowView> {
        let side = self.axis_side();
        PaneMenuWrite::of(&mut self.core, side)
    }
    // The hot layer calls, each one line onto the view that owns its rule.
    pub(crate) fn layer_facts(&self, capabilities: Option<FeedCapabilities>) -> LayerFacts {
        self.layer_read().facts(capabilities)
    }
    pub fn layer_switched_on(&self, layer: ChartLayer, style: &ChartStyle) -> bool {
        self.layer_read().switched_on(layer, style)
    }
    /// The last frame's geometry, lent out for a hit test — see [`PaneHitTest`].
    pub(crate) fn hit_test(&self) -> PaneHitTest<'_> {
        PaneHitTest {
            frame: &self.frame,
            price_view: self.price_view_of(LaneSide::Trail),
            pointed_view: self.price_view_of(self.pointed_side()),
            drawings: &self.drawings,
            orderflow: self.orderflow.as_ref(),
            hover_pos: self.hover_pos,
            projection: self.drawing_projection(),
        }
    }

    /// The side of the pane `at` stands on, by the divider the last draw
    /// published; `None` off the chart.
    pub(super) fn side_at(&self, at: egui::Pos2) -> Option<LaneSide> {
        let chart = flow_rect(self.frame.chart_area?.egui());
        self.frame.sides.side_at(chart, at.into())
    }

    /// The side under the hovering pointer, or without one the pane's own.
    pub(super) fn pointed_side(&self) -> LaneSide {
        let under = (self.hover_pos).and_then(|at| self.side_at(drawings::pos(at)));
        under.unwrap_or_else(|| self.axis_side())
    }

    /// The price scale of `side` over `chart`, on the last draw's fit.
    fn input_scale(&self, side: LaneSide, chart: egui::Rect) -> Option<PriceScale> {
        let auto = self.frame.auto_range?;
        let own = self.frame.sides.rect(flow_rect(chart), side);
        Some((self.price_view_of(side)).scale(auto, own.top, own.bottom))
    }

    /// The marks this pane lends its companions: its store and the object
    /// its editor holds — see [`SharedSource`].
    pub(crate) fn shared_source(&self) -> SharedSource<'_> {
        SharedSource {
            drawings: &self.drawings,
            content_editing: self.gestures.content_editing,
        }
    }

    /// One pane's side of the quick range — see [`quick_range::QuickRangeView`].
    pub(super) fn quick_range_view(
        &self,
        tab: u64,
        side: PaneSide,
    ) -> quick_range::QuickRangeView<'_> {
        quick_range::QuickRangeView {
            owner: crate::surfaces::drawing_chrome::QuickRangeOwner {
                tab,
                side,
                pane: self.id,
                revision: self.pagination_revision(),
                layout: self.layout_id().map(|id| id.0),
            },
            projection: self.drawing_projection(),
            presets: self.drawings.preset_context(()),
        }
    }

    /// `id` namespaces the pane's egui interaction ids and must be unique
    /// among the panes on screen.
    fn new(id: u64, spec: impl Into<BarConfiguration>, orderflow: Option<OrderflowView>) -> Self {
        let lit = orderflow.as_ref().map(|of| of.settings_panel.lights_on());
        let drawings = Drawings::on_canvas(quantick_appearance::ChartSurface::pane(lit).into());
        let worker = quantick_shell_runtime::indicator_worker::spawn();
        let layers = quantick_layers::LayerState::new(render_registry::standard().layers());
        Self {
            core: PaneCore::new(id, spec.into(), orderflow, worker, drawings, layers),
            layer_renderers: render_registry::standard(),
            frame: PaneFrame::default(),
            header_controls: Default::default(),
            price_axis_levels: Vec::new(),
            price_band_label: std::sync::Arc::from(bands::PRICE_BAND_LABEL),
            hover_pos: None,
            paper_hud_anchor: None,
            context_menu: PaneContextMenu::default(),
        }
    }

    /// Whether any placed or in-flight drawing is a fixed-range volume profile, the second consumer
    /// of the footprint ladders, keeping accumulation on while the layer is hidden. O(drawings),
    /// once per frame, never on the ingestion path.
    pub(super) fn wants_range_profile(&self) -> bool {
        self.drawings
            .items()
            .iter()
            .map(|drawing| drawing.tool)
            .chain(self.drawings.draft().map(|draft| draft.tool))
            .any(|tool| tool.id() == quantick_drawings::frvp::TOOL_ID)
    }

    /// The footprint setup this chart draws with: its own once configured
    /// here, else the window's last one. See [`PaneFootprint::config`].
    pub fn footprint_config<'a>(
        &'a self,
        window: &'a quantick_stores::footprint_config::FootprintConfig,
    ) -> &'a quantick_stores::footprint_config::FootprintConfig {
        self.presentation.footprint.config.resolve(window)
    }

    #[cfg(test)]
    /// Give this chart its own footprint setup, the way the settings window
    /// does when a knob moves on it.
    pub fn set_footprint_override(
        &mut self,
        config: Option<quantick_stores::footprint_config::FootprintConfig>,
    ) {
        self.presentation.footprint.config.set_own(config);
    }

    /// Leave nothing of a pane that is off the canvas: its last draw, and the
    /// help popup that hung from its band.
    pub(crate) fn clear_hidden(&mut self) {
        self.frame.clear_hidden();
        self.header_controls.clear();
        if let Some(view) = &mut self.orderflow {
            view.settings_panel.set_help(false);
        }
    }

    /// An egui interaction id scoped to this pane.
    pub(super) fn interaction_id(&self, name: &'static str) -> egui::Id {
        egui::Id::unique((name, self.id))
    }

    /// The palette this pane paints with: order flow takes the plot surface's.
    pub fn palette(&self, ctx: &egui::Context) -> std::sync::Arc<crate::theme::Palette> {
        let get = || crate::theme::get(ctx);
        let flow = |_| crate::theme::surface(ctx, self.surface());
        self.orderflow.as_ref().map_or_else(get, flow)
    }
    /// The theme surface this pane paints on: paper, or the flow pane lit or not.
    pub fn surface(&self) -> quantick_appearance::ChartSurface {
        let lights = |view: &OrderflowView| view.settings_panel.lights_on();
        quantick_appearance::ChartSurface::pane(self.orderflow.as_ref().map(lights))
    }
    /// The style this pane's plot paints with, from the window's `style`.
    pub fn plot_style(&self, style: &ChartStyle, ctx: &egui::Context) -> ChartStyle {
        let palette = self.palette(ctx);
        self.presentation.candles.resolve(style, &palette.resolved)
    }

    /// [`quantick_chart::pane_split::plot_lane_view`] for this pane's tape.
    pub(crate) fn plot_lane_view(&self) -> Option<quantick_orderflow::LaneView> {
        super::lane_rail::lane(self).map(quantick_chart::pane_split::plot_lane_view)
    }

    /// This pane's regions inside `area`, carved once so the input handler and
    /// the renderer can never disagree about a boundary; `lay_out` puts the strip on the trail.
    pub(super) fn plot_areas(&self, area: egui::Rect, capabilities: FeedCapabilities) -> PlotAreas {
        let mut sizing = [PaneSizing::Auto; quantick_chart::indicator_views::MAX_PANES];
        let panes = self.pane_sizing(&mut sizing);
        let axis = self.price_view_of(self.axis_side());
        let mut areas = plot_split_with_metrics(
            area,
            gutter_strip_px(self.plot_lane_view(), self.live_strip_width(capabilities)),
            panes,
            axis.axis_metrics(self.frame.axis_metrics, !panes.is_empty()),
        );
        let grab_left = axis.grab_left(flow_rect(areas.price_gutter));
        areas.grab_left = grab_left.max(area.left());
        areas.capsules = self.frame.capsules.map(|c| c.map(EguiRect::egui));
        areas.split_sides(self.tape_modes().0, super::lane_rail::lane(self));
        // A sub-pane ends with the candles: nothing under the tape takes the pointer.
        let candles = bands::drawing_area(areas.chart, self.frame.candles_right);
        for slot in &mut areas.indicator_panes {
            slot.rect = slot.rect.with_max_x(slot.rect.right().min(candles.right()));
        }
        areas
    }

    #[cfg(any(feature = "harness", test))]
    pub(crate) fn first_indicator_pane_center(&self) -> Option<egui::Pos2> {
        self.frame
            .bands
            .get(1)
            .map(|band| drawings::pos(band.rect.center()))
    }

    /// Handle mouse navigation, TradingView-style:
    /// - drag the candles → pan time (x; from live, a sideways drag) and price (y);
    /// - scroll over them → zoom time;
    /// - drag the bottom time strip left/right → zoom time (spread candles);
    /// - drag the right price gutter up/down → zoom the price scale;
    /// - scroll over either axis → zoom that axis;
    /// - double-click a candle → the chart settings; open canvas → back to live
    ///   at the overview spacing, keeping the price scale;
    /// - double-click the price gutter → resume automatic price fitting.
    ///
    /// The native Tape owns its time navigation: dragging moves its history,
    /// scrolling zooms its window, and double-clicking returns it to live.
    pub fn handle_navigation(
        &mut self,
        ui: &egui::Ui,
        area: egui::Rect,
        chrome: &mut PaneChrome<'_>,
    ) {
        self.sync_price_axis_mode();
        self.take_the_hand(ui, area);
        let tool = chrome.toolrail.tool();
        (self.layer_write()).unhide_for_tool(tool, chrome.style, chrome.layers);
        // The magnet applies to every anchor gesture, placement and re-drag
        // alike: a handle that snaps only while you first draw it would make
        // the second edit undo the precision of the first. An object's own
        // magnet joins it on that object's drags (`pointer_gestures`).
        let magnet = chrome.toolrail.magnet();
        // For inspector placement and manager centring: no axes, no live lane.
        self.frame.axis_metrics = crate::theme::get(ui.ctx()).resolved.axis_metrics();
        self.frame.plot_area = Some(pixel_rect(area));
        self.core.open_gutter();
        let side = self.axis_side();
        let areas = self.plot_areas(area, chrome.capabilities);
        (self.core.price_view_mut(side)).set_gutter_width(areas.price_gutter.width());
        self.frame.chart_area = Some(pixel_rect(areas.chart));
        let history_right = self.frame.candles_right.unwrap_or(areas.chart.right());
        self.core.model.candles_px = history_right - areas.chart.left();
        // One carve for placement, hit-testing, dragging and the paint after them.
        let bands = crate::bands::BandGeometry {
            auto_range: self.frame.auto_range,
            price_view: self.price_view_of(LaneSide::Trail),
            candles_right: self.frame.candles_right,
            indicators: &self.core.indicators,
            price_label: &self.price_band_label,
        }
        .bands(&areas);
        let tool_armed = self.handle_placement(ui, &areas, &bands, chrome);
        let total = self.slots();

        // Chart body: `canvas_gestures` pans and zooms it.
        let plot = areas.plot();
        let chart = ui.interact(
            plot,
            self.interaction_id("chart_nav"),
            egui::Sense::click_and_drag(),
        );
        // Under a closed axis's band the pointer's marks and the menu stay the chart's.
        let hand = ui.input(|i| i.pointer.press_origin().or(i.pointer.latest_pos()));
        let scaled = hand.is_some_and(|at| primary_button::on_scaled_plot(&areas, at));
        let axes = ["price_nav", "trail_price_nav"].into_iter();
        let axes = axes.filter_map(|id| ui.ctx().read_response(self.interaction_id(id)));
        let shown = (axes.filter(|_| scaled)).fold(chart.clone(), |shown, axis| shown.union(axis));
        // No order starts there, so one armed or aimed reads no price.
        let idle = chrome.paper.desk.armed.is_none() && !chrome.paper.desk.gesture.aim_held;
        // Under an armed tool neither the placement surface nor the chart reads as hovered, so
        // the pointer itself says where it is.
        let hover = if tool_armed {
            (ui.input(|i| i.pointer.latest_pos())).filter(|_| ui.rect_contains_pointer(plot))
        } else {
            shown.hover_pos().filter(|_| idle || !scaled)
        };
        self.hover_pos = hover.map(drawings::px);
        self.quick_range_view(chrome.tab, chrome.side).handle(
            ui,
            (&bands, &areas),
            history_right,
            total,
            magnet,
            chrome,
        );
        self.handle_context_menu(&shown, &areas, &bands, chrome);
        let hand = gesture_input::hand(ui, None);
        // A press acts where the button went down, not where its frame left the hand, and
        // chrome under either place keeps it.
        let places = [hand.at, hand.pressed_at.or(hand.at)].map(|at| at.map(egui::Pos2::from));
        let [pointer_position, acts_at] = places;
        let on = |hit: &dyn Fn(egui::Pos2) -> bool| places.into_iter().flatten().any(hit);
        let modifiers = ui.input(|input| input.modifiers);
        let button = |read: fn(&egui::PointerState) -> bool| ui.input(|input| read(&input.pointer));
        let primary_pressed = button(egui::PointerState::primary_pressed);
        let primary_down = button(egui::PointerState::primary_down);
        let primary_released = button(egui::PointerState::primary_released);
        // Floating chrome is opaque to the pointer: over it the chart sets no cursor, selects
        // nothing and starts no drag. A drag begun on the canvas keeps running across it.
        let over_chrome = on(&|at| gesture_input::over_chrome(ui, at));
        let pointer = SharedPointer {
            position: pointer_position.map(drawings::px),
            area: drawings::px_rect(bands::drawing_area(areas.chart, self.frame.candles_right)),
            over_chrome,
            pressed: primary_pressed,
            down: primary_down,
            released: primary_released,
            history_right,
            total,
            magnet,
        };
        let paper_layer_visible = self.layer_visible(ChartLayer::PaperTrading, chrome.style);
        let under = acts_at.and_then(|position| self.side_at(position));
        let side = (self.core).order_side(under, primary_pressed, primary_down || primary_released);
        (chrome.paper.desk).follow_pan(chrome.side.index(), self.core.take_pan(primary_pressed));
        let paper_gesture = primary_button::PaperArbitration {
            scale: self.input_scale(side, areas.chart),
            tape: side == LaneSide::Tape,
            aim_area: areas.sides.reach(flow_rect(areas.chart), side).egui(),
            projection: &self.drawing_projection(),
            drawings: &self.core.drawings,
            layer_visible: paper_layer_visible,
            lane_handle: super::lane_rail::lane_handle(self, areas.chart, ui.ctx()),
            picked_trade: self.frame.picked_trade,
        }
        .handle(ui, chrome, &areas, &bands, &pointer, tool_armed);
        let aims = chrome.paper_takes_input && chart.hovered() && chrome.paper.order_in_hand();
        self.core.keep_hand(paper_gesture || aims);
        // Any strategy instance bound to a drawing holds it, armed or not:
        // its extent is that strategy's window.
        let anchors = chrome.strategies.anchors(self.core.id);
        let held = |id| anchors.is_some_and(|anchors| anchors.for_drawing(id).is_some());
        let (gestures, drawings, projection) = self.core.drawing_gestures();
        let outcome = gestures.handle_pointer_tool(
            drawings,
            &projection,
            gesture::PointerFrame {
                bands: &bands,
                cached_bands: &self.frame.bands,
                pointer: &SharedPointer {
                    position: acts_at.map(drawings::px),
                    ..pointer
                },
                on_pane_chrome: on(&|at| primary_button::pane_chrome_hit(&areas, at)),
                click_only: on(&|at| primary_button::beside_closed_axis(&areas, at)),
                alt: modifiers.alt,
                shift: modifiers.shift,
                double_clicked: chart.double_clicked(),
                paper_gesture,
                pointer_tool: chrome.toolrail.tool() == Tool::Pointer,
                shared_pick: chrome.shared_pick,
                shared: chrome.shared,
                held: &held,
            },
        );
        if let Some(cursor) = outcome.cursor {
            ui.ctx().set_cursor_icon(gesture_input::cursor_icon(cursor));
        }
        *chrome.begin_text_edit |= outcome.begin_text_edit;
        chrome.shared = outcome.shared;
        // Whether the primary button is still the chart's this frame. An armed tool, a drawing
        // being dragged and a grabbed paper line each take it, and only it: the wheel, both axis
        // gutters, the time strip, the lane and pane dividers, the collapse chevrons and the
        // middle-button pan added below keep answering. A primary drag with a tool armed is that
        // tool's second anchor, so it cannot also pan, which is why the middle button does.
        let primary_free = !tool_armed && !outcome.consumed && !paper_gesture;
        self.handle_canvas_gestures(
            ui,
            super::canvas_gestures::CanvasInput {
                chart: &chart,
                area: plot,
                total,
                primary_free,
                scroll_taken: chrome.paper.consumed_scroll(),
            },
        );

        axes_and_panes::handle_axis_gestures(self, ui, &areas, chrome, paper_gesture);

        if total > 0 {
            axes_and_panes::handle_indicator_pane_gestures(self, ui, &areas, chrome, primary_free);
        }
    }

    /// The drawing tool's placement gesture; true while a tool is armed.
    fn handle_placement(
        &mut self,
        ui: &egui::Ui,
        areas: &PlotAreas,
        bands: &bands::Bands,
        chrome: &mut PaneChrome<'_>,
    ) -> bool {
        // A drawing tool consumes the *primary button*, not the chart: pan, wheel zoom, pane
        // dividers and collapse chevrons keep working while one is armed (audit S2).
        let placement_id = self.interaction_id("drawing_placement");
        #[cfg(any(feature = "harness", test))]
        let hand = self
            .gestures
            .parked_hand
            .map(|hand| (hand.constrain, hand.position));
        #[cfg(not(any(feature = "harness", test)))]
        let hand: Option<(quantick_drawings::Constrain, quantick_drawings::Px)> = None;
        let options = gesture::PlacementOptions {
            tool: chrome
                .toolrail
                .tool()
                .drawing_tool()
                .filter(|_| self.layout.drawing_scope_ready()),
            magnet: chrome.toolrail.magnet(),
            constrain: if ui.input(|input| input.modifiers.shift) {
                quantick_drawings::Constrain::Level
            } else {
                hand.map_or(quantick_drawings::Constrain::Free, |hand| hand.0)
            },
            parked_position: hand.map(|hand| hand.1),
        };
        let (gestures, drawings, projection) = self.core.drawing_gestures();
        let placement = gesture_input::update_placement(
            gestures,
            drawings,
            &projection,
            gesture_input::PlacementInput {
                ui,
                areas,
                bands,
                id: placement_id,
                history_right: self.frame.candles_right.unwrap_or(areas.chart.right()),
            },
            options,
            gesture::PlacementDefaults {
                presets: chrome.presets,
                repeat: chrome.toolrail.repeat(),
            },
        );
        if placement.completion.arm_pointer {
            chrome.toolrail.arm(Tool::Pointer);
        }
        *chrome.begin_text_edit |= placement.completion.begin_text_edit;
        placement.tool_armed
    }

    /// The HUD anchor cached by the last draw, if the paper layer was
    /// painted on the pane that owns order entry.
    #[must_use]
    pub fn paper_hud_anchor(&self) -> Option<(PixelRect, PriceScale)> {
        self.paper_hud_anchor
    }
}

#[cfg(test)]
use quantick_chart::indicator_session::SlotId;

#[cfg(test)]
impl ChartPane {
    pub(crate) fn request_indicator_guide(&mut self, slot: SlotId, enabled: bool) {
        self.model.ask(
            quantick_chart_interaction::pane_ask::PaneAsk::IndicatorGuide {
                slot: slot.0,
                enabled,
            },
        );
    }

    /// Stand in for the gesture that raises a settings request, so the app's
    /// side of the wiring can be tested without driving egui through a pane
    /// layout it would have to re-derive.
    pub fn request_settings(&mut self, slot: SlotId) {
        let ask = quantick_chart_interaction::pane_ask::PaneAsk::IndicatorSettings(slot.0);
        self.model.ask(ask);
    }
}

/// The menus' door into the pane: the read-only view they draw from, and the
/// hand-off of every [`PaneMenuIntent`] they answer with to its owner.
impl ChartPane {
    /// The menu component beside the read-only view it draws from, borrowed
    /// apart so the menu can own its state while it reads the pane's.
    pub(crate) fn menu_parts<'a>(
        &'a mut self,
        capabilities: FeedCapabilities,
        style: &'a crate::style::ChartStyle,
        strategies: Option<&'a crate::strategy_anchors::PaneStrategies>,
        market: &quantick_stores::market_settings::MarketSettingsStore,
    ) -> (
        &'a mut PaneContextMenu,
        &'a mut quantick_chart_interaction::pane::Model,
        PaneMenuRead<'a, OrderflowView>,
    ) {
        let trades = self.price_view_of(self.axis_side()).trades();
        let pane = MenuPane {
            layers: PaneLayerRead {
                layers: &self.core.layers,
                orderflow: self.core.orderflow.as_ref(),
                state: &self.core.series.state,
                footprint: &self.core.presentation.footprint,
                style: &self.core.presentation.candles,
                drawings: &self.core.drawings,
            },
            indicators: &self.core.indicators,
            series: self.core.series.read(&self.core.spec),
            on_tape: self.core.model.menu.on_tape,
            lane_reference_ms: self.frame.lane_reference_ms,
            drawings_key: self.core.layout.drawings_key.as_ref(),
            trades,
        };
        let view = menu_read(pane, market, strategies, capabilities, style);
        (&mut self.context_menu, &mut self.core.model, view)
    }

    /// Where the chart-layer submenu button was painted — see
    /// [`PaneContextMenu::chart_layers_center`].
    #[cfg(any(feature = "harness", test))]
    pub(crate) fn chart_layers_menu_center(&self) -> Option<egui::Pos2> {
        self.context_menu.chart_layers_center()
    }

    /// The layer menu, drawn and applied: what the right-click opens.
    pub fn draw_layer_menu(&mut self, ui: &mut egui::Ui, chrome: &mut PaneChrome<'_>) {
        let intents = {
            let strategies = chrome.strategies.pane(self.id);
            let (menu, model, view) =
                self.menu_parts(chrome.capabilities, chrome.style, strategies, chrome.market);
            if ui.input(|input| input.pointer.any_click()) {
                chrome.paper.sends_from(chrome.side.index());
            }
            let hosts = PaneMenuHosts {
                paper: &mut *chrome.paper,
            };
            menu.draw_layer_menu(ui, &view, model, hosts)
        };
        self.apply_menu_intents(intents, chrome);
    }

    /// The secondary click on the canvas: what the press resolves (the price,
    /// the tape flag, the drawing, the placing entries), the layer menu it
    /// opens, and the rename an outside click commits when the menu closes.
    ///
    /// One arm of [`ChartPane::handle_navigation`], called once per frame.
    pub(super) fn handle_context_menu(
        &mut self,
        chart: &egui::Response,
        areas: &PlotAreas,
        bands: &bands::Bands,
        chrome: &mut PaneChrome<'_>,
    ) {
        // The armed pencil's right-click opens its own bar here; an open menu closes.
        let menu = chrome.toolrail.tool().pencil_bar().is_none();
        if !menu && chart.secondary_clicked() {
            (chrome.drawing_chrome)
                .edit()
                .ask_from_menu(self.core.id, Default::default());
        }
        // The price under a right-click, remembered before the menu eats
        // the pointer: the trade section places orders at it.
        if menu
            && chart.secondary_clicked()
            && let Some(position) = chart.interact_pointer_pos()
            && let Some(side) = self.side_at(position)
            && let Some(scale) = self.input_scale(side, areas.chart)
            && let Some(press) = ContextPress::resolve(
                position,
                (side, scale),
                bands,
                &self.drawing_projection(),
                &self.core.drawings,
                self.frame.candles_right.unwrap_or(areas.chart.right()),
            )
        {
            let select =
                self.context_menu
                    .open_at(&mut self.core.model, press, &self.core.drawings);
            self.apply_menu_intents(select, chrome);
        }
        // Right-click: what is on this canvas, and what is not. Secondary
        // button only, so it shares no gesture with the pan, the zoom or the
        // drawing tools — a pan that ends anywhere never opens it.
        if menu || chart.context_menu_opened() {
            crate::menus::context_menu(chart, |ui| match menu {
                true => self.draw_layer_menu(ui, chrome),
                false => ui.close(),
            });
        }
        let count = self.core.drawings.owned_count();
        let clear = self.context_menu.draw_clear_objects_confirm(
            &mut self.core.model,
            &chart.ctx,
            areas.chart,
            count,
            self.core.id,
        );
        self.apply_menu_intents(clear, chrome);
        // While the menu is open the pointer is reading it, not the chart, so
        // no crosshair chases it across the candles behind it.
        if chart.context_menu_opened() {
            self.hover_pos = None;
        } else {
            let commit = self
                .context_menu
                .close(&mut self.core.model, &self.core.drawings);
            self.apply_menu_intents(commit, chrome);
        }
    }

    /// Apply a frame's menu intents in the order they were asked.
    pub(crate) fn apply_menu_intents(
        &mut self,
        intents: impl IntoIterator<Item = PaneMenuIntent>,
        chrome: &mut PaneChrome<'_>,
    ) {
        for intent in intents {
            self.apply_menu_intent(intent, chrome);
        }
    }

    /// One menu choice, applied by its owner ([`apply_menu`]); what it asks of
    /// the tool rail, the caret and the drawing chrome is carried out here.
    pub(crate) fn apply_menu_intent(
        &mut self,
        choice: PaneMenuIntent,
        chrome: &mut PaneChrome<'_>,
    ) {
        if let PaneMenuIntent::SetLayerVisible { layer, visible } = choice {
            return self.core.menu_layers.push((layer, visible));
        }
        let window = MenuWindow {
            layer_actions: chrome.layers,
            market: chrome.market,
            strategies: chrome.strategies,
            paper: &mut **chrome.paper,
            presets: chrome.presets,
            repeat: chrome.toolrail.repeat(),
            now: quantick_shell_runtime::metrics::instant_now(),
        };
        let outcome = apply_menu(self.menu_write(), window, choice);
        if outcome.arm_pointer {
            chrome.toolrail.arm(Tool::Pointer);
        }
        *chrome.begin_text_edit |= outcome.begin_text_edit;
        if let Some(ask) = outcome.objects {
            chrome
                .drawing_chrome
                .edit()
                .ask_from_menu(self.core.id, ask);
        }
    }
}

/// What a time pane's capsule and the tape's seam read from the window.
pub(crate) struct SideChrome<'a> {
    pub style: &'a ChartStyle,
    pub capabilities: FeedCapabilities,
    pub tz: quantick_engine::civil::TzOffset,
    /// The word the feed speaks this frame, if any yet.
    pub link: Option<quantick_chart::connection_state::Link>,
    /// What the empty part of a tape with nothing coming says.
    pub seam_words: Option<String>,
}

/// What the flow pane's side headers read from its tab this frame.
pub(crate) struct SideRowChrome<'a> {
    pub style: &'a ChartStyle,
    pub capabilities: FeedCapabilities,
    pub tz: quantick_engine::civil::TzOffset,
    pub inputs: BarInputAvailability,
    /// The bars are being rebuilt.
    pub rebuilding: bool,
    /// The word the feed speaks this frame: the TAPE plate's tooltip says it.
    pub link: Option<quantick_chart::connection_state::Link>,
}

impl ChartPane {
    /// One layer glyph: its lamp the *switch*, not what the source lets through
    /// it, with what blocks it beside it, read through the calls the pane's layer
    /// menu and `layers.visibility.set` read.
    pub(crate) fn header_glyph(
        &self,
        toggle: LayerToggle,
        style: &ChartStyle,
        capabilities: FeedCapabilities,
    ) -> LayerGlyph {
        LayerGlyph {
            toggle,
            on: self.layer_switched_on(toggle.layer(), style),
            blocked: self.layer_blocked(toggle.layer(), capabilities),
        }
    }

    /// Paint what this pane wears over the chart just drawn: a time chart's capsule,
    /// docked at its header's right end, or the flow tape's seam. Answers what a
    /// press on the capsule asked for.
    pub(crate) fn draw_capsules(
        &mut self,
        ui: &mut egui::Ui,
        side: PaneSide,
        chrome: &SideChrome<'_>,
        model: &quantick_ui_model::pane_header::State,
    ) -> Option<quantick_ui_model::pane_header::Intent> {
        self.frame.capsules = [None; 2];
        // Nothing on the chart, nothing to switch: the overlay owns it.
        if self.slots() == 0 {
            return None;
        }
        let chart = self.frame.chart_rect?.egui();
        let area = self.frame.area.map_or(chart, EguiRect::egui);
        if side == PaneSide::Flow {
            self.draw_tape_marks(ui, chart, area.top(), chrome);
            return None;
        }
        let glyph = |toggle| self.header_glyph(toggle, chrome.style, chrome.capabilities);
        let capsule =
            Some(Capsule::of(CapsuleSide::Time, glyph, None)).filter(|c| !c.is_empty())?;
        let height = crate::theme::get(ui.ctx()).layout(crate::time_header::HEIGHT_PX);
        let right = area.right() - quantick_workspace::canvas::PANE_MENU_BUTTON_PX;
        let header =
            egui::Rect::from_x_y_ranges(area.left()..=right, area.top() - height..=area.top());
        let (mut intent, painted) = (None, &mut self.header_controls);
        let at = (CapsuleSide::Time, self.core.id);
        self.frame.capsules[0] =
            draw_docked_capsule(ui, &capsule, header, at, painted, &mut intent, model)
                .map(pixel_rect);
        intent
    }

    /// The tape's seam, over the tape just drawn.
    fn draw_tape_marks(&self, ui: &egui::Ui, chart: egui::Rect, top: f32, chrome: &SideChrome<'_>) {
        let Some(state) = self.flow_header_state() else {
            return;
        };
        let (left, right, split) = (chart.left(), chart.right(), self.frame.lane_divider_x);
        let sides = flow_sides(Some(state.shown_view), left, right, split);
        let Some((_, left, right)) = sides
            .into_iter()
            .flatten()
            .find(|(side, ..)| *side == CapsuleSide::Tape)
        else {
            return;
        };
        let side_rect = egui::Rect::from_x_y_ranges(left..=right, top..=chart.bottom());
        if let Some(x) = self.seam_x(&state, chrome, side_rect) {
            let held = self
                .orderflow
                .as_ref()
                .and_then(|tape| tape.book_held_at_ms());
            let line = chrome.seam_words.as_deref();
            let words = quantick_chart::market_fold::seam_words(line, held, chrome.tz);
            crate::pane_header::draw_tape_seam(ui, side_rect, x, chrome.link, words.lines());
        }
    }

    /// The row of side headers under the band, split where this frame's chart split:
    /// it paints after the chart so the two can never disagree, even under a drag.
    /// Answers what a press on it asked for and whether the indicators were clicked.
    pub(crate) fn draw_flow_sides(
        &mut self,
        ui: &mut egui::Ui,
        row: egui::Rect,
        chrome: &SideRowChrome<'_>,
        model: &quantick_ui_model::pane_header::State,
    ) -> (Option<quantick_ui_model::pane_header::Intent>, bool) {
        use crate::pane_header::{BarsPart, SideHeader, draw_side_header};
        // An open settings panel takes the end of the row with the end of the chart.
        let row = self
            .frame
            .area
            .map_or(row, |area| row.with_max_x(area.right));
        // The row's fill, and the rule closing it against the chart.
        let palette = crate::theme::get(ui.ctx());
        let fill =
            quantick_chart::pane_scene::side_row_fill_prim(crate::scene_painter::flow_rect(row));
        crate::scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &[fill], &palette);
        crate::pane_header::paint_rule(ui, row);
        let state = self.flow_header_state();
        let shown = state.map(|state| state.shown_view);
        let headers = side_headers(shown, row.left(), row.right(), self.frame.lane_divider_x);
        // The flow band refreshed the header model before this draw.
        let Some(bars) = model.header.as_ref() else {
            return (None, false);
        };
        let (mut intent, mut indicators) = (None, false);
        for (index, (side, left, right)) in headers.into_iter().flatten().enumerate() {
            let parts = side_parts(side, index == 0, state.is_some());
            let scale = state.and_then(|state| state.sample_of(side));
            let glyph = |toggle| self.header_glyph(toggle, chrome.style, chrome.capabilities);
            let capsule = Some(Capsule::of(side, glyph, scale))
                .filter(|capsule| parts.capsule && self.slots() > 0 && !capsule.is_empty());
            let (chart, tz, link) = (&self.core.series.state, chrome.tz, chrome.link);
            // How far the side's data reaches, and on the tape whether more is coming.
            let clock =
                move || SideLabel::of(side, chart, tz, link).map_or_else(String::new, |l| l.text());
            let header = SideHeader {
                which: side,
                salt: self.core.id,
                pad_left: parts.pad_left,
                plate: parts.plate,
                clock: &clock,
                bars: parts.bars.then_some(BarsPart {
                    header: bars,
                    selection: &mut self.core.spec,
                    inputs: chrome.inputs,
                    rebuilding: chrome.rebuilding,
                }),
                window: state.as_ref().filter(|_| parts.window),
                capsule,
            };
            let rect = egui::Rect::from_x_y_ranges(left..=right, row.y_range());
            let painted = &mut self.header_controls;
            indicators |= draw_side_header(ui, rect, header, painted, &mut intent, model);
        }
        super::lane_rail::paint_flow_divider(self, ui, row.top(), shown);
        (intent, indicators)
    }

    /// Where the tape's seam stands, on a live tape with nothing coming.
    fn seam_x(
        &self,
        state: &FlowHeaderState,
        chrome: &SideChrome<'_>,
        side: egui::Rect,
    ) -> Option<f32> {
        use quantick_chart::market_fold::{last_print_ms, seam_shown, tape_seam_x};
        let owner = self.orderflow.as_ref()?;
        let held_at = owner.book_held_at_ms();
        let owner = seam_shown(state.shown_view, chrome.link, held_at).then_some(owner)?;
        let now = owner
            .cached_live_end_ms()
            .filter(|_| owner.tape_end().is_live())?;
        let times = (
            now,
            last_print_ms(&self.series.state)?,
            owner.live_lane_window_ms(self.series.state.bars()),
        );
        tape_seam_x(
            owner.cached_config(),
            [side.left(), side.width(), side.height()],
            times,
        )
    }

    /// The view and sizes a flow pane's chrome shows; `None` without an
    /// order-flow view. A sample is there only while its target is on, the one
    /// size rule `orderflow.bubbles.size.set` judges by too.
    pub(crate) fn flow_header_state(&self) -> Option<FlowHeaderState> {
        let owner = self.orderflow.as_ref()?;
        let tick_chart = self.series.state.tick_membership().is_some();
        let facts = BubbleScalePane::of(owner.cached_config(), tick_chart);
        let scale = |sample: BubbleSample| {
            let target = sample.target();
            facts
                .may_scale(target.into())
                .then(|| owner.bubble_display_scale(target))
        };
        Some(FlowHeaderState::of(
            &owner.cached_config().live_lane,
            scale(BubbleSample::Candle),
            scale(BubbleSample::Tape),
            self.frame.lane_reference_ms,
            owner.lane_window_setting(),
        ))
    }

    /// A press on this pane's header, applied by its owner ([`apply_header`]).
    pub(crate) fn apply_header_intent(&mut self, intent: HeaderIntent, actions: &mut LayerActions) {
        apply_header(self.menu_write(), actions, intent);
    }
}
