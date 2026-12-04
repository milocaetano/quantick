//! The seam between the account and the performance report.
//!
//! The window, the calendar and the trades tab live in `paper_report`. What
//! is here is the split borrow that hands the account's `ReportEnv` to the
//! window's state, plus the one-line wrappers that keep every control-plane
//! and harness name exactly where its callers already look.

use super::PaperAccount;
#[cfg(any(feature = "scenario-harness", test))]
use crate::paper_report::LedgerScope;
#[cfg(any(feature = "scenario-harness", test))]
use crate::timezone::TzOffset;
#[cfg(any(feature = "scenario-harness", test))]
use quantick_paper::report::calendar::DaySet;

impl PaperAccount {
    // ------------------------------------------------------------------
    // Report and ledger
    //
    // The window, the calendar and the trades tab live in `paper_report`;
    // the account gathers its `ReportEnv`. What stays here is the seam
    // between the two. Every wrapper below is one line for that reason and
    // not because a layer was added for its own sake - the control plane
    // and the harness hooks call these names, and a name the operator
    // already knows must not move because the code behind it did.
    // ------------------------------------------------------------------

    /// The report state *and* the environment the account hands it
    /// (`quantick_paper::PaperAccount::report_env`), together.
    ///
    /// Together deliberately. Every method on the state that reads the
    /// session takes the env, so a caller needs both at once - and asking
    /// for them one at a time would borrow the whole host twice.
    /// Destructuring is what makes the two borrows visibly disjoint: the
    /// env borrows the account, the state is the window's own.
    pub(crate) fn report_parts(
        &mut self,
    ) -> (
        &mut crate::paper_report::ReportState,
        crate::paper_report::ReportEnv<'_>,
    ) {
        let Self { report, core, .. } = self;
        (report, core.report_env())
    }

    /// Open the report window (`QUANTICK_PAPER_REPORT_AUTOSTART`).
    #[cfg(any(feature = "scenario-harness", test))]
    pub(crate) fn autostart_report(&mut self) {
        let (report, env) = self.report_parts();
        report.autostart_report(&env);
    }

    /// Open the report with its month grid expanded (`QUANTICK_PAPER_CALENDAR`).
    #[cfg(any(feature = "scenario-harness", test))]
    pub(crate) fn autostart_calendar(&mut self, days: DaySet) {
        let (report, env) = self.report_parts();
        report.autostart_calendar(days, &env);
    }

    /// Point the ledger at one instrument's saved history, or all of them.
    #[cfg(any(feature = "scenario-harness", test))]
    pub(crate) fn set_ledger_scope(&mut self, scope: LedgerScope) {
        self.report.set_ledger_scope(scope);
    }

    /// Fold every day in the ledger shut (`QUANTICK_LEDGER_FOLD`).
    #[cfg(any(feature = "scenario-harness", test))]
    pub(crate) fn autostart_folded_days(&mut self, tz: TzOffset) {
        let (report, env) = self.report_parts();
        report.autostart_folded_days(tz, &env);
    }

    /// Reveal `pages` pages of saved history (`QUANTICK_LEDGER_PAGES`).
    #[cfg(any(feature = "scenario-harness", test))]
    pub(crate) fn autostart_ledger_pages(&mut self, pages: usize) {
        self.report.autostart_ledger_pages(pages);
    }

    /// Open or collapse the report's trade list (`QUANTICK_PAPER_REPORT_LIST`).
    #[cfg(any(feature = "scenario-harness", test))]
    pub(crate) fn set_report_list_open(&mut self, open: bool) {
        self.report.set_report_list_open(open);
    }
}

#[cfg(test)]
impl PaperAccount {
    /// Test-only: the report state this host holds.
    ///
    /// The report's own tests moved out with the report, and a handful of
    /// them still need a host that journals to a real folder, because they
    /// are about the journal rather than the arithmetic. Reading, not
    /// reaching: the state's fields stay private to its own module, so a
    /// test in `paper_report` gets at them exactly the way that module
    /// does.
    pub(crate) fn report_state(&self) -> &crate::paper_report::ReportState {
        &self.report
    }

    /// Test-only: the report state, mutably.
    pub(crate) fn report_state_mut(&mut self) -> &mut crate::paper_report::ReportState {
        &mut self.report
    }
}
