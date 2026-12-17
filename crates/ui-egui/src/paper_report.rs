//! Native IO and painting for the one report model owned by each paper account.
use eframe::egui;
use quantick_engine::civil::TzOffset;
use quantick_paper::pnl::PnlReader;
#[cfg(any(feature = "scenario-harness", test))]
use quantick_paper::report::calendar::DaySet;
use quantick_paper::report::layout::*;
use quantick_paper::report::readout::LedgerTotals;
use quantick_ui_model::UpdateSession;
#[cfg(test)]
use quantick_ui_model::paper_report::LoadedReport;
use quantick_ui_model::paper_report::{Effects, Intent, LedgerIntent, Model, State};

mod curve;
mod ledger;
mod rows;
#[cfg(any(feature = "scenario-harness", test))]
mod scroll_probe;
mod sessions;
mod tables;
mod window;

#[cfg(test)]
use quantick_paper::report::HistoryRow;
pub(crate) use quantick_paper::report::LoadedHistory;
pub(crate) use quantick_paper::report::ledger_rows::LedgerScope;
pub(crate) use quantick_paper::report::snapshot::{OpenRow, ReportEnv};
pub(crate) use quantick_paper::report::{ReportView, SourceFilter};
pub(crate) use quantick_shell_runtime::paper_report::ReportState;
#[cfg(test)]
use quantick_trading::ClosedTrade;
pub(crate) use quantick_ui_model::paper_report::LedgerAction;

fn draw_history_warning(ui: &mut egui::Ui, history: &LoadedHistory) {
    if let Some(warning) = history.scan_warning() {
        ui.label(
            egui::RichText::new(warning)
                .color(crate::theme::get(ui.ctx()).warn())
                .small(),
        );
    }
}

#[derive(Default)]
struct NativeView {
    report_table_layout: Option<(egui::FontId, f32, f32, Vec<f32>)>,
    report_layout_revision: u64,
    #[cfg(any(feature = "scenario-harness", test))]
    scroll_probe: scroll_probe::Probe,
}

struct Paint<'a, 's> {
    updates: &'a mut UpdateSession<'s, Model>,
    native: &'a mut NativeView,
}
impl std::ops::Deref for Paint<'_, '_> {
    type Target = State;
    fn deref(&self) -> &State {
        self.updates.state()
    }
}
impl Paint<'_, '_> {
    fn update(&mut self, intent: Intent) {
        self.updates.update(intent);
    }
    fn ledger(&mut self, intent: LedgerIntent) {
        self.update(Intent::Ledger(intent));
    }
    fn ensure_report_view(&mut self, tz: TzOffset, pnl: PnlReader<'_>) {
        if let Some(receipt) = self.project_report(tz, pnl) {
            self.update(Intent::InstallReport(receipt));
        }
        if self.native.report_layout_revision != self.report_layout_revision() {
            self.native.report_table_layout = None;
            self.native.report_layout_revision = self.report_layout_revision();
        }
    }
}

/// What the report window keeps between frames: the table layout it measured
/// and the wheel probe. The report's model state is the account's
/// (`ReportState`); this is lent that state each frame it paints.
#[derive(Default)]
pub(crate) struct ReportWindow {
    native: NativeView,
}

impl ReportWindow {
    pub(crate) fn draw_window(
        &mut self,
        state: &mut ReportState,
        ctx: &egui::Context,
        tz: TzOffset,
        env: &ReportEnv<'_>,
    ) -> Effects {
        let native = &mut self.native;
        state
            .with(env, |updates| {
                Paint { updates, native }.draw_window(ctx, tz, env)
            })
            .1
    }
    pub(crate) fn draw_trades_tab(
        &mut self,
        state: &mut ReportState,
        ui: &mut egui::Ui,
        tz: TzOffset,
        env: &ReportEnv<'_>,
        live: &[std::path::PathBuf],
    ) -> Option<LedgerAction> {
        let native = &mut self.native;
        state
            .with(env, |updates| {
                Paint { updates, native }.draw_trades_tab(ui, tz, env, live)
            })
            .1
            .ledger
    }
}

/// The report state's harness and test controls: plain model updates a
/// capture or a test arranges a report with.
#[cfg(any(feature = "scenario-harness", test))]
pub(crate) trait ReportHarness {
    fn autostart_report(&mut self, env: &ReportEnv<'_>);
    fn autostart_calendar(&mut self, days: DaySet, env: &ReportEnv<'_>);
    fn set_ledger_scope(&mut self, scope: LedgerScope);
    fn autostart_folded_days(&mut self, tz: TzOffset, env: &ReportEnv<'_>);
    fn autostart_ledger_pages(&mut self, pages: usize);
    fn set_report_list_open(&mut self, open: bool);
}
#[cfg(any(feature = "scenario-harness", test))]
impl ReportHarness for ReportState {
    fn autostart_report(&mut self, env: &ReportEnv<'_>) {
        self.update(Intent::Symbols(Default::default()));
        self.open(env);
    }
    fn autostart_calendar(&mut self, days: DaySet, env: &ReportEnv<'_>) {
        self.autostart_report(env);
        self.update(Intent::Days(days));
        self.update(Intent::DatesOpen(true));
    }
    fn set_ledger_scope(&mut self, scope: LedgerScope) {
        self.update(Intent::Ledger(LedgerIntent::Scope(scope)));
    }
    fn autostart_folded_days(&mut self, tz: TzOffset, env: &ReportEnv<'_>) {
        self.event(Intent::Ledger(LedgerIntent::EnsureLoaded), env);
        self.update(Intent::Ledger(LedgerIntent::Timezone(tz)));
        let folds = self.project_day_folds(false, env.live_closes());
        self.update(Intent::Ledger(LedgerIntent::FoldDays(folds)));
    }
    fn autostart_ledger_pages(&mut self, pages: usize) {
        self.update(Intent::Ledger(LedgerIntent::Pages(pages)));
    }
    fn set_report_list_open(&mut self, open: bool) {
        self.update(Intent::ListOpen(open));
    }
}

/// Test-only controls over the report state.
#[cfg(test)]
pub(crate) trait ReportTestControls {
    fn reload_ledger(&mut self, env: &ReportEnv<'_>);
    fn is_open(&self) -> bool;
    fn rescope_ledger(&mut self, env: &ReportEnv<'_>);
    fn set_day_collapsed(&mut self, day: crate::paper_calendar::CivilDate, collapsed: bool);
    fn show_toast(&mut self, message: String);
    fn saved_rows_loaded(&self) -> Option<&[HistoryRow]>;
    fn revealed_pages(&self) -> usize;
    fn view_rows(&self) -> Option<&[HistoryRow]>;
}
#[cfg(test)]
impl ReportTestControls for ReportState {
    fn reload_ledger(&mut self, env: &ReportEnv<'_>) {
        self.event(Intent::Ledger(LedgerIntent::Reload), env);
    }
    fn is_open(&self) -> bool {
        self.report_open()
    }
    fn rescope_ledger(&mut self, env: &ReportEnv<'_>) {
        self.event(Intent::Ledger(LedgerIntent::Rescope), env);
    }
    fn set_day_collapsed(&mut self, day: crate::paper_calendar::CivilDate, collapsed: bool) {
        self.update(Intent::Ledger(LedgerIntent::FoldDay(day, collapsed)));
    }
    fn show_toast(&mut self, message: String) {
        self.update(Intent::Toast(message));
    }
    fn saved_rows_loaded(&self) -> Option<&[HistoryRow]> {
        self.history_cache()
            .as_ref()
            .map(|cache| cache.rows.as_slice())
    }
    fn revealed_pages(&self) -> usize {
        self.ledger_pages()
    }
    fn view_rows(&self) -> Option<&[HistoryRow]> {
        self.report_view().as_ref().map(|view| view.rows.as_slice())
    }
}
#[cfg(test)]
mod tests;
