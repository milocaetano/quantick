//! The app's owners answering `quantick_control_handlers`' owner traits: the
//! report half of the tab's paper desk, a chart pane's analysis, and the
//! control access's journal.

use quantick_control_handlers::{JournalAccess, analysis::AnalysisPane, trade::DeskReport};
use quantick_paper::report::ledger_state::{LedgerView, LedgerViewChange};

use crate::control::ControlAccess;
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

impl JournalAccess for ControlAccess {
    fn record_event(
        &mut self,
        event: quantick_control_host::journal::NewEvent,
    ) -> quantick_control::wire::WireU64 {
        self.append_event(event)
    }
    fn now_unix_ms(&self) -> i64 {
        quantick_shell_runtime::metrics::wall_clock_ms()
    }
    fn recorded_actor(&self) -> Option<(quantick_control::wire::ActorKind, &str)> {
        self.recorded_author()
            .map(|recorded| (recorded.actor_kind, recorded.client_name.as_str()))
    }
}
