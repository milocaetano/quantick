//! The forming bar's progress on a market's price tag: switched in the
//! market settings document, for the market a tab shows. The read is
//! `quantick_ui_model::tab_layout::LayoutRead::bar_progress_on`.
use quantick_ui_model::tab_layout::market_of;

impl crate::app::chart_layers_wiring::LayerWiring<'_> {
    /// Switch the progress line on tab `tab`'s market's price tag, saved with
    /// the market settings; whether it changed, `None` for a tab that is gone.
    /// The one writer, for the named call and the axis menu's drained wish.
    pub(crate) fn set_bar_progress(&mut self, tab: u64, on: bool) -> Option<bool> {
        let (venue, symbol) = market_of(self.tabs.by_id(tab)?);
        let now = quantick_shell_runtime::metrics::instant_now();
        let market = self.workspace.files.layouts_mut().market_mut();
        Some(market.set_bar_progress(venue, symbol, on, now))
    }
}
