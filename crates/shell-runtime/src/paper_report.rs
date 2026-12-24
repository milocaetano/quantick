//! The paper account's report state: the one report model each account owns,
//! with its native effects, and none of the painting.
//!
//! The report window and the trades ledger are painted by `ui-egui`, which
//! keeps the layout it measures and the wheel probe beside the painter and
//! lends this state to it, one frame at a time, through [`ReportState::with`].
//! Everything else the report does - opening, re-reading when the journal
//! changes, the ledger view, the saved rows an export lists - is plain model
//! updates and lives here, so the account that holds the state can too.
use quantick_engine::civil::TzOffset;
use quantick_paper::pnl::PnlReader;
use quantick_paper::report::HistoryRow;
use quantick_paper::report::snapshot::{ReportChange, ReportEnv, ReportReadout};
use quantick_ui_model::paper_report::io::{JournalAnswer, JournalRead, local_effects};
use quantick_ui_model::paper_report::{Effects, Intent, LedgerIntent, Model, State};
use quantick_ui_model::{Adapter, UpdateSession};

use crate::latest_read::{LatestRead, Read};

/// The model state of one account's report and what its updates delivered.
pub struct ReportState {
    adapter: Adapter<Model, (), Effects>,
    report_read: LatestRead<JournalRead>,
    ledger_read: LatestRead<JournalRead>,
}

impl Read for JournalRead {
    type Found = JournalAnswer;
    fn run(&self) -> JournalAnswer {
        Self::run(self)
    }
}

impl Default for ReportState {
    fn default() -> Self {
        Self {
            adapter: Adapter::new((), std::convert::identity),
            report_read: LatestRead::default(),
            ledger_read: LatestRead::default(),
        }
    }
}

impl std::ops::Deref for ReportState {
    type Target = State;
    fn deref(&self) -> &State {
        &self.adapter.model_state
    }
}

impl ReportState {
    /// Run `paint` against the model and answer what it returned plus the
    /// effects it delivered. A journal read it asks for runs beside the frame;
    /// the report and the ledger keep what they show until it lands here.
    pub fn with<R>(
        &mut self,
        env: &ReportEnv<'_>,
        paint: impl FnOnce(&mut UpdateSession<'_, Model>) -> R,
    ) -> (R, Effects) {
        self.land_reads(env);
        let (report, ledger) = (&mut self.report_read, &mut self.ledger_read);
        let mut read_beside = |mut effects: Effects| {
            if let Some(load) = effects.load.take() {
                let read = JournalRead::new(load, env);
                let slot = if read.is_ledger() {
                    &mut *ledger
                } else {
                    &mut *report
                };
                slot.ask(read);
            }
            (effects, None)
        };
        let mut output = Effects::default();
        let result = self.adapter.with_updates(
            |effects| output.append_delivered(effects),
            |(), session| session.with_local_effects(&mut read_beside, paint),
        );
        (result, output)
    }

    /// A ledger read asked for before a change may hold the live file a new
    /// close opened, whose trades the session lists itself: never show it.
    fn drop_ledger_read(&mut self) {
        self.ledger_read = LatestRead::default();
    }

    /// The session lists the trades of its live files itself. A read asked
    /// for before one was opened would list them a second time: ask again.
    fn renew_ledger_read(&mut self, env: &ReportEnv<'_>) {
        let wanted = self.ledger_read.wanted();
        if let Some(read) = wanted.filter(|read| !read.knows_live_files(env)) {
            let again = read.again(env);
            self.ledger_read.ask(again);
        }
    }

    /// Tell the model the journal moved. A session's report being read is
    /// read again instead of giving way to the ordinary one.
    fn journal_moved(&mut self, intent: Intent, env: &ReportEnv<'_>) {
        self.drop_ledger_read();
        let wanted = self.report_read.wanted();
        let session = wanted
            .filter(|read| read.is_session())
            .map(|read| read.again(env));
        self.event(intent, env);
        if let Some(read) = session {
            self.report_read.ask(read);
        }
    }

    /// Show the journal reads that finished since the last call.
    fn land_reads(&mut self, env: &ReportEnv<'_>) {
        self.renew_ledger_read(env);
        let answers = [self.report_read.poll(), self.ledger_read.poll()];
        self.land(answers, env);
    }

    /// Wait for the journal reads under way, for a caller that must answer now.
    pub fn finish_reads(&mut self, env: &ReportEnv<'_>) {
        self.renew_ledger_read(env);
        // A refused session report asks for the ordinary one.
        while self.report_read.wanted().is_some() || self.ledger_read.wanted().is_some() {
            let answers = [self.report_read.finish(), self.ledger_read.finish()];
            self.land(answers, env);
        }
    }

    fn land(&mut self, answers: [Option<JournalAnswer>; 2], env: &ReportEnv<'_>) {
        for answer in answers.into_iter().flatten() {
            let refused = matches!(answer, JournalAnswer::Scoped(Err(_)));
            self.adapter.update(answer.intent(env.pnl));
            // The refused read took the place of the report's own.
            if refused && self.report_reading() {
                let load = self.adapter.update(Intent::ReloadReport).load;
                if let Some(load) = load {
                    self.report_read.ask(JournalRead::new(load, env));
                }
            }
        }
    }

    /// [`Self::with`], reading the journal before it answers.
    fn with_now<R>(
        &mut self,
        env: &ReportEnv<'_>,
        read: impl FnOnce(&mut UpdateSession<'_, Model>) -> R,
    ) -> R {
        self.finish_reads(env);
        self.adapter.with_updates(
            |_| {},
            |(), session| {
                session.with_local_effects(&mut |effects| local_effects(effects, env), read)
            },
        )
    }

    /// Read the report for `change`, as the control plane asks.
    pub fn change(
        &mut self,
        change: Option<ReportChange>,
        tz: TzOffset,
        env: &ReportEnv<'_>,
    ) -> ReportReadout {
        self.with_now(env, |updates| {
            quantick_ui_model::paper_report::io::report(updates, change, tz, env)
        })
    }

    pub fn update(&mut self, intent: Intent) -> Effects {
        if matches!(intent, Intent::Scoped(_)) {
            self.report_read = LatestRead::default();
        }
        self.adapter.update(intent)
    }

    /// One intent through the model with the report's local effects.
    pub fn event(&mut self, intent: Intent, env: &ReportEnv<'_>) {
        self.with(env, |updates| updates.update(intent));
    }

    /// Install the projection of the report for `tz` when the model is due one.
    pub fn ensure_report_view(&mut self, tz: TzOffset, pnl: PnlReader<'_>) {
        if let Some(receipt) = self.project_report(tz, pnl) {
            self.update(Intent::InstallReport(receipt));
        }
    }

    pub fn open(&mut self, env: &ReportEnv<'_>) {
        self.event(Intent::Open(env.symbol.to_owned()), env);
    }

    pub fn reset(&mut self, env: &ReportEnv<'_>) {
        self.event(Intent::ClearFilters(env.symbol.to_owned()), env);
    }

    pub fn trades_dir_changed(&mut self, env: &ReportEnv<'_>) {
        self.report_read = LatestRead::default();
        self.drop_ledger_read();
        self.event(Intent::DirectoryChanged, env);
    }

    pub fn symbol_changed(&mut self) {
        self.drop_ledger_read();
        self.update(Intent::SymbolChanged);
    }

    pub fn journal_changed(&mut self, env: &ReportEnv<'_>) {
        self.journal_moved(Intent::JournalChanged, env);
    }

    pub fn history_imported(&mut self, env: &ReportEnv<'_>) {
        self.journal_moved(Intent::HistoryImported, env);
    }

    pub fn journal_edited(&mut self, env: &ReportEnv<'_>) {
        self.journal_moved(Intent::JournalEdited, env);
    }

    pub fn selected_trade(&self) -> Option<usize> {
        self.adapter.model_state.selected_trade()
    }

    pub fn clear_selected_trade(&mut self) -> bool {
        let selected = self.chart_pick().is_some();
        self.update(Intent::Ledger(LedgerIntent::ClearSelection));
        selected
    }

    /// The saved trades the ledger lists, loaded first when nothing has been.
    pub fn saved_rows(&mut self, env: &ReportEnv<'_>) -> &[HistoryRow] {
        self.with_now(env, |updates| {
            updates.update(Intent::Ledger(LedgerIntent::EnsureLoaded));
        });
        self.history_cache()
            .as_ref()
            .map_or(&[], |cache| cache.rows.as_slice())
    }

    pub fn ledger_view(
        &mut self,
        change: &quantick_paper::report::ledger_state::LedgerViewChange,
    ) -> (quantick_paper::report::ledger_state::LedgerView, bool) {
        let before = self.sessions().view.clone();
        self.update(Intent::Ledger(LedgerIntent::View(change.clone())));
        (self.sessions().view.clone(), self.sessions().view != before)
    }
}

#[cfg(test)]
#[path = "paper_report_tests.rs"]
mod paper_report_tests;
