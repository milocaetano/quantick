//! Getting trades in and out of the journal folder: the host's half.
//!
//! The import and export dialogs run off the UI thread and answer through a
//! channel, and an export file is stamped from the wall clock — the three
//! things the headless account may not do. What they carry is the account's:
//! the rows it closed this session, the CSV it spells them in, and the
//! journal home it copies into.

use quantick_control_handlers::trade_journal::ExportRefusal;
use quantick_paper::account::journal_export;
use quantick_platform::dialog::{DialogAnswer, DialogKind, DialogRequest};
use std::path::PathBuf;

use super::{PaperAccount, elide_path};
use crate::paper_report::HistoryRow;

impl PaperAccount {
    // ------------------------------------------------------------------
    // Import
    // ------------------------------------------------------------------

    /// Ask for a folder whose trades should be copied into the journal
    /// home, off the UI thread — the manual way in for legacy folders the
    /// startup consolidation cannot reach (an old working directory, a
    /// backup). One dialog at a time.
    pub(crate) fn start_import(&mut self) {
        if self.import_rx.is_open() {
            self.set_toast("SIM: an import is already running.".to_owned());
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
    pub(crate) fn poll_import(&mut self) {
        let Some(((), DialogAnswer::Chosen(source))) = self.import_rx.poll() else {
            return;
        };
        let summary = crate::paper_home::consolidate_into(self.trades_dir(), &[source]);
        self.set_toast(crate::paper_home::import_toast(&summary));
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
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(0))
            .unwrap_or(0);
        journal_export(rows, &self.pnl_book(), stamp)
    }

    /// The panel's export without the thread: write the file now and answer
    /// where it landed, for the control call. Refused while the panel's own
    /// export is still writing.
    pub(crate) fn export_now(&mut self) -> Result<(PathBuf, usize), ExportRefusal> {
        if self.export_rx.is_some() {
            return Err(ExportRefusal::Running);
        }
        let export = self.build_export().ok_or(ExportRefusal::Nothing)?;
        let dir = self.trades_dir().to_path_buf();
        let path = dir.join(&export.file_name);
        std::fs::create_dir_all(&dir)
            .and_then(|()| std::fs::write(&path, &export.text))
            .map_err(|error| ExportRefusal::Write(error.to_string()))?;
        Ok((path, export.count))
    }

    /// Write everything the ledger lists (this session plus the saved
    /// history, in the ledger's scope) to one CSV, off the UI thread. The
    /// toast answers with the path or the failure.
    pub(crate) fn start_export(&mut self) {
        if self.export_rx.is_some() {
            self.set_toast("SIM: an export is already running.".to_owned());
            return;
        }
        let Some(export) = self.build_export() else {
            self.set_toast("SIM: nothing to export yet - close a trade first.".to_owned());
            return;
        };
        let count = export.count;
        let dir = self.trades_dir().to_path_buf();
        let path = dir.join(export.file_name);
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let result = std::fs::create_dir_all(&dir)
                .and_then(|()| std::fs::write(&path, export.text))
                .map(|()| (path, count));
            let _ = sender.send(result);
        });
        self.export_rx = Some(receiver);
    }

    /// Land the export's result, if it arrived.
    pub(crate) fn poll_export(&mut self) {
        let Some(receiver) = &self.export_rx else {
            return;
        };
        let Ok(result) = receiver.try_recv() else {
            return;
        };
        self.export_rx = None;
        match result {
            Ok((path, count)) => {
                tracing::info!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "PAPER_TRADES_EXPORTED",
                    path = %path.display(),
                    trades = count,
                    "exported the simulated trade history"
                );
                self.set_toast(format!("Exported {count} trades to {}", elide_path(&path)));
            }
            Err(error) => {
                tracing::warn!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "PAPER_TRADES_EXPORT_FAILED",
                    %error,
                    action = "export_not_saved",
                    "could not write the trade export"
                );
                self.set_toast(
                    "SIM: could not write the export - see the log for the path.".to_owned(),
                );
            }
        }
    }
}
