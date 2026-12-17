//! The app's owners answering `quantick_control_handlers`' owner traits: the
//! report half of the tab's paper desk and a chart pane's analysis.

use quantick_control_handlers::{analysis::AnalysisPane, trade::DeskReport};
use quantick_paper::report::ledger_state::{LedgerView, LedgerViewChange};

use crate::pane::ChartPane;
use crate::paper_trading::PaperTrading;

// The report and the ledger are this host's window state (`paper_report`'s
// egui adapter), so only they are answered here; every trade call is
// `TradeDesk`'s own impl over the tab's paper this dereferences to.
impl DeskReport for PaperTrading {
    fn report_change(
        &mut self,
        change: Option<quantick_paper::report::snapshot::ReportChange>,
        tz: quantick_engine::civil::TzOffset,
    ) -> quantick_paper::report::snapshot::ReportReadout {
        let (report, env) = (**self).account_mut().report_parts();
        report.change(change, tz, &env)
    }
    fn reset_report(&mut self) {
        let (report, env) = (**self).account_mut().report_parts();
        report.reset(&env);
    }
    fn show_report(&mut self, report: quantick_paper::report::scope::PreparedReport) {
        (**self)
            .account_mut()
            .report
            .update(quantick_ui_model::paper_report::Intent::Scoped(Box::new(
                report,
            )));
    }
    fn selected_trade_index(&self) -> Option<usize> {
        (**self).account().selected_trade_index()
    }
    fn ledger_view(&mut self, change: &LedgerViewChange) -> (LedgerView, bool) {
        (**self).account_mut().report_parts().0.ledger_view(change)
    }
}

impl AnalysisPane for ChartPane {
    fn pane_id(&self) -> u64 {
        self.id
    }
    fn indicators(&self) -> &quantick_chart::indicator_views::IndicatorViews {
        &self.indicators
    }
    fn drawings(&self) -> &quantick_drawings::Drawings<quantick_drawings::DrawingTool> {
        &self.drawings
    }
}
