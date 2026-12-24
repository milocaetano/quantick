//! Journal reads shared by native and headless report hosts.
use std::path::PathBuf;

use quantick_paper::pnl::PnlReader;
use quantick_paper::rates;
use quantick_paper::report::LoadedHistory;
use quantick_paper::report::session_edit::SessionEditError;
use quantick_paper::report::snapshot::{ReportChange, ReportEnv, ReportReadout};
use quantick_paper::report::{journals, scope};

use super::{Effects, Intent, Load, LoadedLedger, LoadedReport};

pub fn report(
    updates: &mut crate::UpdateSession<'_, super::Model>,
    change: Option<ReportChange>,
    tz: quantick_engine::civil::TzOffset,
    env: &ReportEnv<'_>,
) -> ReportReadout {
    if let Some(change) = change {
        let reload = matches!(change, ReportChange::Sources(_));
        let intent = match change {
            ReportChange::Sources(sources) => Intent::Source(sources),
            ReportChange::Days(days) => Intent::Days(days),
            ReportChange::Period(period) => Intent::Period(period),
            ReportChange::Symbols(symbols) => Intent::Symbols(symbols),
            ReportChange::Merge(currency) => Intent::Merge(currency),
        };
        updates.update(intent);
        if reload || !updates.state().report_open() || updates.state().report().is_none() {
            updates.update(Intent::Reveal(env.symbol.to_owned()));
        }
    }
    let state = updates.state();
    // An inspection immediately after a filter change may need a fresh cut.
    // Borrow it for this answer without installing it or touching the window.
    let projection = state.project_report(tz, env.pnl);
    let view = projection
        .as_ref()
        .and_then(|receipt| receipt.view.as_deref())
        .or(state.report_view().as_ref());
    ReportReadout {
        days: state.picked_days().clone(),
        open: state.report_open(),
        loaded: state.report().is_some(),
        source: state.report_source(),
        symbol: state.report_symbol().map(str::to_owned),
        symbols: state.report_symbols_chosen().iter().cloned().collect(),
        merge: view.map(|view| view.merge.clone()).unwrap_or_default(),
        window: if state.picked_days().is_empty() {
            state.report_period().phrase()
        } else {
            state.picked_days().label()
        },
        scope: state.report_scope_label().map(str::to_owned),
        trade_count: view.map_or(0, |view| view.positions.len()),
        unreadable_files: state
            .report()
            .as_ref()
            .map_or(0, |history| history.unreadable_files),
        skipped_rows: state
            .report()
            .as_ref()
            .map_or(0, |history| history.problem_rows),
        net_points: view.map_or_else(Default::default, |view| view.report.net_points),
    }
}

/// One journal read, holding all it needs, so any thread can run it.
pub struct JournalRead {
    load: Load,
    dir: PathBuf,
    symbol: String,
    /// Journal files still being written; the ledger lists their trades itself.
    live: Vec<PathBuf>,
}

/// What a [`JournalRead`] found on disk.
pub enum JournalAnswer {
    Scoped(Result<Box<scope::PreparedReport>, SessionEditError>),
    Report(LoadedReport),
    Ledger(LoadedHistory, Vec<String>),
}

impl JournalRead {
    #[must_use]
    pub fn new(load: Load, env: &ReportEnv<'_>) -> Self {
        Self {
            load,
            dir: env.dir.to_path_buf(),
            symbol: env.symbol.to_owned(),
            live: env.session_journal_paths.to_vec(),
        }
    }

    /// Whether this read answers the ledger and not the report window.
    #[must_use]
    pub fn is_ledger(&self) -> bool {
        matches!(self.load, Load::Ledger(_))
    }

    /// Whether this read answers a session's report, asked for by name.
    #[must_use]
    pub fn is_session(&self) -> bool {
        matches!(self.load, Load::Scoped(..))
    }

    /// Whether it leaves out every file the session is writing now.
    #[must_use]
    pub fn knows_live_files(&self, env: &ReportEnv<'_>) -> bool {
        self.live == env.session_journal_paths
    }

    /// The same read, of the journal as it is now.
    #[must_use]
    pub fn again(&self, env: &ReportEnv<'_>) -> Self {
        Self::new(self.load.clone(), env)
    }

    #[must_use]
    pub fn run(&self) -> JournalAnswer {
        let dir = &self.dir;
        match &self.load {
            Load::Scoped(request, tz) => {
                JournalAnswer::Scoped(scope::prepare(dir, request.clone(), *tz).map(Box::new))
            }
            Load::Report(symbols) => JournalAnswer::Report(LoadedReport {
                history: journals::load_symbols(dir, symbols),
                symbols: journals::symbols(dir),
                rates: rates::read_store(&rates::store_path(dir)),
            }),
            Load::Ledger(scope) => JournalAnswer::Ledger(
                journals::load(dir, scope.folder(&self.symbol), &self.live),
                journals::symbols(dir),
            ),
        }
    }
}

impl JournalAnswer {
    /// The model step that shows this answer.
    #[must_use]
    pub fn intent(self, pnl: PnlReader<'_>) -> Intent {
        match self {
            Self::Scoped(Ok(prepared)) => Intent::Scoped(prepared),
            Self::Scoped(Err(error)) => Intent::Toast(format!("Report: {error}")),
            Self::Report(loaded) => Intent::LoadedReport(loaded),
            Self::Ledger(history, symbols) => {
                Intent::LoadedLedger(LoadedLedger::new(history, symbols, pnl))
            }
        }
    }
}

/// Answer the effects' journal read at once, for a caller that needs it now.
pub fn local_effects(mut effects: Effects, env: &ReportEnv<'_>) -> (Effects, Option<Intent>) {
    let load = effects.load.take();
    let receipt = load.map(|load| JournalRead::new(load, env).run().intent(env.pnl));
    (effects, receipt)
}
