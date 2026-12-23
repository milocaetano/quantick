//! The paper account's report state: the one report model each account owns,
//! with its native effects, and none of the painting.
//!
//! The report window and the trades ledger are painted by `ui-egui`, which
//! keeps the layout it measures and the wheel probe beside the painter and
//! lends this state to it, one frame at a time, through [`ReportState::with`].
//! Everything else the report does - opening, re-reading when the journal
//! changes, the ledger view, the saved rows an export lists - is plain model
//! updates and lives here, so the account that holds the state can too.
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use quantick_engine::civil::TzOffset;
use quantick_paper::pnl::PnlReader;
use quantick_paper::report::HistoryRow;
use quantick_paper::report::snapshot::{ReportChange, ReportEnv, ReportReadout};
use quantick_ui_model::paper_report::io::{JournalAnswer, JournalRead, local_effects};
use quantick_ui_model::paper_report::{Effects, Intent, LedgerIntent, Model, State};
use quantick_ui_model::{Adapter, UpdateSession};

/// The model state of one account's report and what its updates delivered.
pub struct ReportState {
    adapter: Adapter<Model, (), Effects>,
    report_read: Reading,
    ledger_read: Reading,
}

/// One journal read under way beside the frame, and the one asked for since:
/// its answer is the only one still wanted.
#[derive(Default)]
struct Reading {
    under_way: Option<Receiver<JournalAnswer>>,
    next: Option<JournalRead>,
}

impl Reading {
    fn ask(&mut self, read: JournalRead) {
        self.next = Some(read);
        if self.under_way.is_none() {
            self.start_next();
        }
    }

    fn start_next(&mut self) {
        let Some(read) = self.next.take() else {
            return;
        };
        let (answer, answers) = channel();
        let work = move || {
            let _ = answer.send(read.run());
        };
        match crate::threads::spawn_detached("quantick-journal-read", work) {
            Ok(()) => self.under_way = Some(answers),
            Err(error) => tracing::error!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "JOURNAL_READ_REFUSED",
                %error,
                "no thread for the journal read"
            ),
        }
    }

    /// The answer, once it is there and nothing newer was asked for.
    fn poll(&mut self) -> Option<JournalAnswer> {
        let answer = match self.under_way.as_ref()?.try_recv() {
            Err(TryRecvError::Empty) => return None,
            answer => answer.ok(),
        };
        self.under_way = None;
        if self.next.is_some() {
            self.start_next();
            return None;
        }
        answer
    }

    /// The last answer asked for, waited for.
    fn finish(&mut self) -> Option<JournalAnswer> {
        let under_way = self.under_way.take();
        match self.next.take() {
            Some(read) => Some(read.run()),
            None => under_way?.recv().ok(),
        }
    }
}

impl Default for ReportState {
    fn default() -> Self {
        Self {
            adapter: Adapter::new((), std::convert::identity),
            report_read: Reading::default(),
            ledger_read: Reading::default(),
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

    /// Show the journal reads that finished since the last call.
    fn land_reads(&mut self, env: &ReportEnv<'_>) {
        let answers = [self.report_read.poll(), self.ledger_read.poll()];
        self.land(answers, env);
    }

    /// Wait for the journal reads under way, for a caller that must answer now.
    pub fn finish_reads(&mut self, env: &ReportEnv<'_>) {
        let answers = [self.report_read.finish(), self.ledger_read.finish()];
        self.land(answers, env);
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
            self.report_read = Reading::default();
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
        self.report_read = Reading::default();
        self.ledger_read = Reading::default();
        self.event(Intent::DirectoryChanged, env);
    }

    pub fn symbol_changed(&mut self) {
        self.ledger_read = Reading::default();
        self.update(Intent::SymbolChanged);
    }

    pub fn journal_changed(&mut self, env: &ReportEnv<'_>) {
        self.event(Intent::JournalChanged, env);
    }

    pub fn history_imported(&mut self, env: &ReportEnv<'_>) {
        self.event(Intent::HistoryImported, env);
    }

    pub fn journal_edited(&mut self, env: &ReportEnv<'_>) {
        self.event(Intent::JournalEdited, env);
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
