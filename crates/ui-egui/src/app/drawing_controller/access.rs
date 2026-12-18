//! Drawing-only access to the workspace's existing stores. No ownership of
//! tabs, feeds, layouts or paper state moves into the controller.
use crate::app::arrangement_host::ArrangementHost;
use crate::drawings;
use crate::pane::{ChartPane, PaneSide};
use crate::scene_painter::EguiRect;
use crate::surfaces::drawing_chrome::DrawingChromeExt as _;
use quantick_drawings::TextSpacing;

pub(crate) struct DrawingReadAccess<'a> {
    tabs: &'a ArrangementHost,
}
impl<'a> DrawingReadAccess<'a> {
    pub(crate) fn new(tabs: &'a ArrangementHost) -> Self {
        Self { tabs }
    }
    fn pane(&self) -> &ChartPane {
        self.tabs[self.tabs.active_index()].drawing_pane()
    }
    fn focused(&self) -> &ChartPane {
        self.tabs[self.tabs.active_index()].focused_pane()
    }
    pub(super) fn text_spacing(&self, on: Option<&drawings::Drawing>) -> TextSpacing {
        let pane = self.pane();
        pane.core.text_spacing(pane.frame.cached_bands(), on)
    }
    pub(super) fn current_range_owner(
        &self,
        requested: Option<crate::surfaces::drawing_chrome::QuickRangeOwner>,
    ) -> Option<crate::surfaces::drawing_chrome::QuickRangeOwner> {
        let requested = requested?;
        let tab = &self.tabs[self.tabs.active_index()];
        let side = tab.stack().side_of(requested.pane)?;
        let pane = tab.pane(side);
        Some(crate::surfaces::drawing_chrome::QuickRangeOwner {
            tab: self.tabs.active_id(),
            side,
            pane: pane.id,
            revision: pane.pagination_revision(),
            layout: pane.layout_id().map(|id| id.0),
        })
    }
    pub(crate) fn authored_count(&self) -> usize {
        self.tabs
            .iter()
            .map(|tab| {
                tab.panes()
                    .map(|(pane, _)| pane.drawings.authored_count())
                    .sum::<usize>()
            })
            .sum()
    }
}
/// The drawing pane's facts the chrome reads, lent by value each frame.
///
/// A new pane fact is a field here and a line in [`DrawingReadAccess::chrome_facts`];
/// readers take it from `DrawingEnv::facts` and tests start from `Default`.
#[derive(Default)]
pub(crate) struct ChromeFacts {
    /// The **stable id** of the tab on screen. An inline edit outlives a tab
    /// switch and must not write into whatever now sits at its index.
    pub tab: u64,
    pub side: PaneSide,
    pub pane_id: u64,
    /// The drawing pane's chart rectangle, `None` before it has been laid out.
    pub chart_area: Option<eframe::egui::Rect>,
    /// The *focused* pane's rectangle, which is not always the one above: a
    /// shared mark can be selected from the chart it is mirrored on. The
    /// object manager opens beside the toolbox button that opened it, and that
    /// button is on the focused pane.
    pub focused_chart_area: Option<eframe::egui::Rect>,
    /// Where the live lane begins. Every popup keeps clear of it: that strip
    /// is where the price the trader is reading is being formed.
    pub candles_right: Option<f32>,
    /// Measured footprint of the stacked flow and indicator legends.
    pub legends: Option<eframe::egui::Rect>,
    /// The visible price range, which is what makes a coordinate drag move at
    /// the same speed on a two-dollar symbol and a hundred-thousand one.
    pub auto_range: Option<(f64, f64)>,
    /// What the pane's Pointer gesture picked for the press in flight:
    /// `Some(None)` is empty canvas, `None` a press the chart never saw.
    pub press_pick: Option<Option<usize>>,
    /// Text spacing on the selected object's band, from the pane's bands.
    pub text_spacing: TextSpacing,
}
impl DrawingReadAccess<'_> {
    pub(super) fn drawings(&self) -> &drawings::Drawings {
        &self.pane().drawings
    }
    pub(super) fn chart_area(&self) -> Option<eframe::egui::Rect> {
        self.pane().frame.chart_area.map(EguiRect::egui)
    }
    /// What `drawing` paints on `chart`, grown by the anchor radius.
    pub(super) fn painted_bounds(
        &self,
        drawing: &drawings::Drawing,
        chart: eframe::egui::Rect,
    ) -> Option<quantick_drawings::PxRect> {
        let pane = self.pane();
        let history_right = pane.frame.candles_right.unwrap_or(chart.right());
        let bands = pane.frame.cached_bands();
        pane.drawing_projection()
            .painted_bounds(drawing, bands, history_right, pane.slots())
    }
    pub(super) fn band(&self, drawing: &drawings::Drawing) -> Option<&crate::bands::Band> {
        crate::bands::band_of(self.pane().frame.cached_bands(), drawing)
    }
    pub(super) fn band_label(&self, drawing: &drawings::Drawing) -> crate::bands::BandLabel {
        crate::bands::label_for(&self.pane().indicators, drawing)
    }
    pub(super) fn chrome_facts(&self) -> ChromeFacts {
        let pane = self.pane();
        let store = &pane.drawings;
        ChromeFacts {
            tab: self.tabs.active_id(),
            side: self.tabs[self.tabs.active_index()].drawing_side(),
            pane_id: pane.id,
            chart_area: pane.frame.chart_area.map(EguiRect::egui),
            focused_chart_area: self.focused().frame.chart_area.map(EguiRect::egui),
            candles_right: pane.frame.candles_right,
            legends: pane
                .frame
                .flow_legend
                .into_iter()
                .chain(pane.frame.indicator_legend)
                .map(EguiRect::egui)
                .reduce(|a, b| a.union(b)),
            auto_range: pane.frame.auto_range,
            press_pick: pane.gestures.press_pick,
            text_spacing: self.text_spacing(store.selected().and_then(|i| store.items().get(i))),
        }
    }
}
pub(crate) struct DrawingAccess<'a> {
    tabs: &'a mut ArrangementHost,
}
impl<'a> DrawingAccess<'a> {
    pub(crate) fn new(tabs: &'a mut ArrangementHost) -> Self {
        Self { tabs }
    }
    fn pane(&self) -> &ChartPane {
        self.tabs[self.tabs.active_index()].drawing_pane()
    }
    fn pane_mut(&mut self) -> &mut ChartPane {
        self.tab_mut().drawing_pane_mut()
    }
    fn tab_mut(&mut self) -> &mut crate::shell::Tab {
        let active = self.tabs.active_index();
        self.tabs.runtime_mut(active)
    }
    /// The saved-defaults context of `side` on `tab`, to be put `on` the
    /// bank: a tab that is gone answers the default canvas's.
    pub(super) fn presets_of(
        &self,
        tab: u64,
        side: PaneSide,
    ) -> quantick_drawings::PresetContext<()> {
        let pane = self.tabs.by_id(tab).map(|tab| &tab.pane(side).drawings);
        quantick_drawings::PresetContext::of_pane(pane, ())
    }
    pub(super) fn target(&self) -> (u64, PaneSide) {
        (
            self.tabs.active_id(),
            self.tabs[self.tabs.active_index()].drawing_side(),
        )
    }
    /// Ctrl+Z or Ctrl+Y: see `quantick_session::tab::history`. `true` when
    /// the step landed on a chart other than the one being drawn on.
    pub(super) fn step_history(&mut self, intent: quantick_drawings::DrawingIntent) -> bool {
        let current = self.target();
        quantick_session::tab::history::step_drawing_history(self.tabs, intent)
            .is_some_and(|stepped| stepped != current)
    }
    /// Esc on a loading History button: cancel the active tab's run.
    pub(super) fn cancel_history(&mut self) -> bool {
        let active = self.tabs.active_index();
        let cancelled = self.tabs.runtime_mut(active).cancel_history();
        !matches!(cancelled, quantick_sources::history_run::Cancelled::Nothing)
    }
    pub(super) fn cancel_paper(&mut self) -> bool {
        let active = self.tabs.active_index();
        self.tabs.runtime_mut(active).paper.cancel_interaction()
    }
    pub(super) fn commit_inline(
        &mut self,
        chrome: &mut crate::surfaces::drawing_chrome::DrawingChromeSurface,
    ) {
        chrome.commit_inline_text(self.tabs);
    }
    pub(super) fn sync_inline(
        &mut self,
        chrome: &crate::surfaces::drawing_chrome::DrawingChromeSurface,
    ) {
        chrome.sync_content_editing(self.tabs);
    }
    pub(super) fn paste_ready(&self) -> bool {
        self.tabs[self.tabs.active_index()]
            .focused_pane()
            .layout
            .drawing_scope_ready()
    }
    pub(super) fn paste(&mut self, drawing: &drawings::Drawing, offset: f32) {
        let tab = self.tab_mut();
        let focused = tab.focused_side();
        for pane in tab.panes_mut() {
            pane.drawings.select(None);
        }
        let _ = tab.pane_mut(focused).drawings.paste(drawing, offset);
    }
    pub(crate) fn remove_authored(&mut self) -> (usize, quantick_ui_model::toast::Panes) {
        let (mut removed, mut panes) = (0, Vec::new());
        for (id, tab) in self.tabs.iter_with_ids_mut() {
            let sides: Vec<PaneSide> = tab.sides().collect();
            for side in sides {
                let taken = tab.pane_mut(side).drawings.remove_authored();
                if taken > 0 {
                    tab.sweep_strategy_orphans(side);
                    removed += taken;
                    panes.push((id, side));
                }
            }
        }
        (removed, panes)
    }
}

impl DrawingAccess<'_> {
    pub(super) fn drawings(&self) -> &drawings::Drawings {
        &self.pane().drawings
    }
    pub(super) fn drawings_mut(&mut self) -> &mut drawings::Drawings {
        let pane = self.pane_mut();
        pane.core
            .drawings
            .set_text_spacing(pane.core.model.viewport.px_per_bar());
        &mut pane.core.drawings
    }
    pub(super) fn remove_strategy(&mut self, id: quantick_drawings::DrawingId) {
        let tab = self.tab_mut();
        let pane = tab.drawing_pane().id;
        tab.core
            .market
            .strategies
            .pane_mut(pane)
            .remove_for_drawing(id);
    }
    // Each destructive operation keeps its original owner even if it clears
    // the selection. The next independent command resolves its owner afresh.
    /// Fold one edit into the target pane's marks. Whatever rode a mark that
    /// went is let go here; the other effects are the caller's.
    pub(super) fn update(
        &mut self,
        intent: quantick_drawings::DrawingIntent,
    ) -> Vec<quantick_drawings::DrawingEffect> {
        let tab = self.tab_mut();
        let side = tab.drawing_side();
        let effects = quantick_drawings::update(&mut tab.pane_mut(side).drawings, intent);
        if quantick_drawings::DrawingEffect::any_strand_riders(&effects) {
            tab.sweep_strategy_orphans(side);
        }
        effects
    }
    pub(super) fn delete_all_drawings(&mut self) -> usize {
        let tab = self.tab_mut();
        let side = tab.drawing_side();
        let deleted = tab.pane_mut(side).drawings.delete_all();
        tab.sweep_strategy_orphans(side);
        deleted
    }
    pub(super) fn selected_value_per_px(&self) -> Option<f64> {
        let pane = self.pane();
        crate::bands::selected_value_per_px(&pane.drawings, pane.frame.cached_bands())
    }
    pub(super) fn retime_selected(&mut self) {
        self.pane_mut().retime_selected();
    }
    #[cfg(any(feature = "drawing-harness", test))]
    pub(super) fn text_note_point(
        &self,
        chrome: &mut crate::surfaces::drawing_chrome::DrawingChromeSurface,
    ) -> Option<quantick_drawings::ChartPoint> {
        let pane = self.pane();
        let slots = pane.slots();
        let close = pane
            .closed_bar(slots.saturating_sub(1))
            .and_then(|bar| rust_decimal::prelude::ToPrimitive::to_f64(&bar.close));
        use quantick_ui_model::drawing_chrome::scenario::{Effect, Intent, SeriesFacts};
        let Some(Effect::Note(plan)) = chrome.scenario(Intent::PlanNote {
            chart_available: pane.frame.chart_area.is_some() && pane.layout.drawing_scope_ready(),
            series: SeriesFacts {
                slots,
                last_close: close,
                auto_range: pane.frame.auto_range,
            },
        }) else {
            return None;
        };
        let time = pane.slot_open_time(plan.slot);
        Some(crate::surfaces::drawing_chrome::launch::NotePlacement::point(plan, time))
    }
}

/// The executor's port; methods the window calls too stay inherent and are
/// lent here unchanged.
impl quantick_ui_model::drawing_chrome::execute::DrawingDesk for DrawingAccess<'_> {
    fn drawings(&self) -> &drawings::Drawings {
        DrawingAccess::drawings(self)
    }
    fn drawings_mut(&mut self) -> &mut drawings::Drawings {
        DrawingAccess::drawings_mut(self)
    }
    fn target(&self) -> (u64, PaneSide) {
        DrawingAccess::target(self)
    }
    fn update(
        &mut self,
        intent: quantick_drawings::DrawingIntent,
    ) -> Vec<quantick_drawings::DrawingEffect> {
        DrawingAccess::update(self, intent)
    }
    fn remove_strategy(&mut self, id: quantick_drawings::DrawingId) {
        DrawingAccess::remove_strategy(self, id);
    }
    fn presets_of(&self, tab: u64, side: PaneSide) -> quantick_drawings::PresetContext<()> {
        DrawingAccess::presets_of(self, tab, side)
    }
    fn drawing_at(&self, tab: u64, side: PaneSide, index: usize) -> Option<&drawings::Drawing> {
        self.tabs.by_id(tab)?.pane(side).drawings.items().get(index)
    }
    fn record(&mut self, tab: u64, side: PaneSide, index: usize, before: drawings::Drawing) {
        if let Some(tab) = self.tabs.by_id_mut(tab) {
            tab.pane_mut(side).drawings.record_edit_of(index, before);
        }
    }
    fn remove_authored(&mut self) -> (usize, quantick_ui_model::toast::Panes) {
        DrawingAccess::remove_authored(self)
    }
    fn delete_all_drawings(&mut self) -> usize {
        DrawingAccess::delete_all_drawings(self)
    }
    fn center_on_drawing(&mut self, index: usize) {
        let pane = self.pane_mut();
        let slots = pane.slots();
        if let Some(chart) = pane.frame.chart_area {
            let points = &pane.drawings.items()[index].points;
            if !points.is_empty() {
                let mid = points.iter().map(|point| point.bar).sum::<f32>() / points.len() as f32;
                pane.model.viewport.center_on_bar(mid, chart.width(), slots);
            }
        }
    }
    fn seed_draft(
        &mut self,
        tab: u64,
        side: PaneSide,
        tool: quantick_drawings::DrawingTool,
        band: &quantick_drawings::DrawingBand,
        points: &[quantick_drawings::ChartPoint],
        opening: quantick_drawings::NewDrawing,
    ) -> bool {
        let Some(tab) = self.tabs.by_id_mut(tab) else {
            return false;
        };
        let pane = tab.pane_mut(side);
        pane.layout.drawing_scope_ready() && pane.drawings.seed_draft(tool, band, points, opening)
    }
    fn watching_strategies(
        &self,
        source: quantick_drawings::DrawingId,
    ) -> Vec<(quantick_strategy::presets::StoredPreset, String)> {
        let tab = &self.tabs[self.tabs.active_index()];
        (tab.core.market.strategies).watching_on(tab.drawing_pane().id, source)
    }
    fn arm_copy(
        &mut self,
        side: PaneSide,
        copy: quantick_drawings::DrawingId,
        spec: &quantick_strategy::presets::StoredPreset,
        label: String,
        alerts: &mut dyn quantick_alerts::delivery::AlertSink,
    ) -> Result<(), quantick_ui_model::error::ModelError> {
        let active = self.tabs.active_index();
        self.tabs
            .runtime_mut(active)
            .arm_strategy_instance(alerts, side, copy, spec, label)
            .map_err(quantick_ui_model::error::ModelError::from)
    }
}
