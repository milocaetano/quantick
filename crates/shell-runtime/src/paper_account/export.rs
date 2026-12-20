//! Getting trades in and out of the journal folder: the host's half.
//!
//! The import and export dialogs run off the UI thread and answer through a
//! channel, and an export file is stamped from the wall clock — the three
//! things the headless account may not do. What they carry is the account's:
//! the rows it closed this session, the CSV it spells them in, and the
//! journal home it copies into.

use quantick_paper::account::journal_export;
use quantick_platform::dialog::{DialogAnswer, DialogKind, DialogRequest};
use std::path::PathBuf;

use quantick_paper::account::elide_path;
use quantick_paper::report::HistoryRow;

use super::PaperAccount;

/// Why an export wrote no file.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ExportFailure {
    /// No saved or closed trade yet.
    Nothing,
    /// The file could not be written.
    Write(String),
}

impl From<ExportFailure> for quantick_control_handlers::session_journal_export::ExportRefusal {
    fn from(failure: ExportFailure) -> Self {
        match failure {
            ExportFailure::Nothing => Self::Nothing,
            ExportFailure::Write(reason) => Self::Write(reason),
        }
    }
}

impl PaperAccount {
    // ------------------------------------------------------------------
    // Import
    // ------------------------------------------------------------------

    /// Ask for a folder whose trades should be copied into the journal
    /// home, off the UI thread — the manual way in for legacy folders the
    /// startup consolidation cannot reach (an old working directory, a
    /// backup). One dialog at a time.
    pub fn start_import(&mut self) {
        if self.import_rx.is_open() {
            self.core
                .set_toast("SIM: an import is already running.".to_owned());
            return;
        }
        let start_dir = Some(self.trades_dir().to_path_buf());
        self.import_rx.open(
            (),
            DialogRequest {
                thread: "quantick-trades-import-picker",
                title: "Import trades from a folder (copies)",
                kind: DialogKind::PickFolder,
                filter: None,
                start_dir,
                file_name: None,
            },
        );
    }

    /// Land the picked folder: copy its history into the journal home and
    /// re-read, so the report answers with the merged truth.
    pub fn poll_import(&mut self) {
        let Some(((), DialogAnswer::Chosen(source))) = self.import_rx.poll() else {
            return;
        };
        let summary = quantick_paper::home::consolidate_into(self.trades_dir(), &[source]);
        self.core
            .set_toast(quantick_paper::home::import_toast(&summary));
        let (report, env) = self.report_parts();
        report.history_imported(&env);
    }

    // ------------------------------------------------------------------
    // Export
    // ------------------------------------------------------------------

    /// Everything the ledger lists, spelled as one CSV named for now, or
    /// `None` with no trade to list.
    fn build_export(&mut self) -> Option<quantick_paper::account::JournalExport> {
        // The saved half of the export, loaded if the ledger has not been
        // drawn yet: an export that silently skipped it because nobody had
        // opened the tab would write a history that is missing most of
        // itself. Cloned out before the session's own rows are appended,
        // since gathering those borrows this host again.
        let mut rows: Vec<HistoryRow> = {
            let (report, env) = self.report_parts();
            report.saved_rows(&env).to_vec()
        };
        rows.extend(self.session_history_rows());
        // The one wall-clock read on this path, and it names a file rather
        // than deciding anything: no venue time says when the trader pressed
        // the button, and the headless account may not ask a clock.
        let stamp = crate::metrics::wall_clock_ms();
        journal_export(rows, &self.pnl_book(), stamp)
    }

    /// Write everything the ledger lists (this session plus the saved
    /// history, in the ledger's scope) to one new CSV and answer where it
    /// landed and how many trades it holds. The panel button and the control
    /// call share this one path; the file is small, so it is written inline.
    pub fn export_now(&mut self) -> Result<(PathBuf, usize), ExportFailure> {
        let export = self.build_export().ok_or(ExportFailure::Nothing)?;
        let dir = self.trades_dir().to_path_buf();
        let path = dir.join(&export.file_name);
        std::fs::create_dir_all(&dir)
            .and_then(|()| std::fs::write(&path, &export.text))
            .map_err(|error| ExportFailure::Write(error.to_string()))?;
        Ok((path, export.count))
    }

    /// The panel's export: the toast answers with the path or the failure.
    pub fn start_export(&mut self) {
        match self.export_now() {
            Ok((path, count)) => {
                tracing::info!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "PAPER_TRADES_EXPORTED",
                    path = %path.display(),
                    trades = count,
                    "exported the simulated trade history"
                );
                self.core
                    .set_toast(format!("Exported {count} trades to {}", elide_path(&path)));
            }
            Err(ExportFailure::Nothing) => {
                self.core
                    .set_toast("SIM: nothing to export yet - close a trade first.".to_owned());
            }
            Err(error) => {
                tracing::warn!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "PAPER_TRADES_EXPORT_FAILED",
                    ?error,
                    action = "export_not_saved",
                    "could not write the trade export"
                );
                self.core.set_toast(
                    "SIM: could not write the export - see the log for the path.".to_owned(),
                );
            }
        }
    }
}
