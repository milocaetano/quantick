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
use quantick_ui_model::paper_report::io::local_effects;
use quantick_ui_model::paper_report::{Effects, Intent, LedgerIntent, Model, State};
use quantick_ui_model::{Adapter, UpdateSession};

/// The model state of one account's report and what its updates delivered.
pub struct ReportState {
    adapter: Adapter<Model, (), Effects>,
}

impl Default for ReportState {
    fn default() -> Self {
        Self {
            adapter: Adapter::new((), std::convert::identity),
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
    /// Run `paint` against the model with the report's local effects answered
    /// from `env`, and answer what it returned plus the effects it delivered.
    pub fn with<R>(
        &mut self,
        env: &ReportEnv<'_>,
        paint: impl FnOnce(&mut UpdateSession<'_, Model>) -> R,
    ) -> (R, Effects) {
        let mut output = Effects::default();
        let result = self.adapter.with_updates(
            |effects| output.append_delivered(effects),
            |(), session| {
                session.with_local_effects(&mut |effects| local_effects(effects, env), paint)
            },
        );
        (result, output)
    }

    /// Read the report for `change`, as the control plane asks.
    pub fn change(
        &mut self,
        change: Option<ReportChange>,
        tz: TzOffset,
        env: &ReportEnv<'_>,
    ) -> ReportReadout {
        self.with(env, |updates| {
            quantick_ui_model::paper_report::io::report(updates, change, tz, env)
        })
        .0
    }

    pub fn update(&mut self, intent: Intent) -> Effects {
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
        self.event(Intent::DirectoryChanged, env);
    }

    pub fn symbol_changed(&mut self) {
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
        let selected = self.selected_trade().is_some();
        self.update(Intent::Ledger(LedgerIntent::ClearSelection));
        selected
    }

    /// The saved trades the ledger lists, loaded first when nothing has been.
    pub fn saved_rows(&mut self, env: &ReportEnv<'_>) -> &[HistoryRow] {
        self.event(Intent::Ledger(LedgerIntent::EnsureLoaded), env);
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
