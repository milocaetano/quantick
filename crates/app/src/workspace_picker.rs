//! The sole in-flight workspace dialog and its terminal answer.
use std::path::PathBuf;

use quantick_platform::dialog::{self, DialogKind, DialogPoll, DialogRequest, PendingDialog};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WorkspacePick {
    Export,
    Import,
}

pub(crate) enum PickerOutcome {
    Idle,
    Cancelled,
    Lost,
    Chosen {
        intent: WorkspacePick,
        path: PathBuf,
    },
}

#[derive(Default)]
pub(crate) struct WorkspacePickerHost {
    pending: Option<(WorkspacePick, PendingDialog)>,
}

impl WorkspacePickerHost {
    pub(crate) fn is_open(&self) -> bool {
        self.pending.is_some()
    }
    pub(crate) fn poll(&mut self) -> PickerOutcome {
        let Some((intent, dialog)) = &self.pending else {
            return PickerOutcome::Idle;
        };
        let outcome = match dialog.poll() {
            DialogPoll::Pending => return PickerOutcome::Idle,
            DialogPoll::Lost => PickerOutcome::Lost,
            DialogPoll::Cancelled => PickerOutcome::Cancelled,
            DialogPoll::Chosen(path) => PickerOutcome::Chosen {
                intent: *intent,
                path,
            },
        };
        self.pending = None;
        outcome
    }
    pub(crate) fn open_export(&mut self, symbol: &str, spec: &crate::state::BarConfiguration) {
        if self.is_open() {
            return;
        }
        let suggested = format!("{} {}", symbol, spec.to_config_string());
        self.open(WorkspacePick::Export, Some(&suggested));
    }
    pub(crate) fn open_import(&mut self) {
        self.open(WorkspacePick::Import, None);
    }
    fn open(&mut self, intent: WorkspacePick, suggested: Option<&str>) {
        if self.is_open() {
            return;
        }
        let start_dir = crate::workspace_bundle::default_dir();
        let (thread, title, kind) = match intent {
            WorkspacePick::Export => {
                // A save dialog starts in the bundle folder even before the first export.
                if let Some(start) = &start_dir {
                    let _ = std::fs::create_dir_all(start);
                }
                (
                    "quantick-workspace-export-picker",
                    "Export workspace",
                    DialogKind::SaveFile,
                )
            }
            WorkspacePick::Import => (
                "quantick-workspace-import-picker",
                "Open workspace",
                DialogKind::PickFile,
            ),
        };
        let request = DialogRequest {
            thread,
            title,
            kind,
            filter: Some(("quantick workspace", &["toml"])),
            start_dir,
            file_name: suggested.map(crate::workspace_bundle::file_name_for),
        };
        self.pending = Some((intent, dialog::open(request)));
    }
}

#[cfg(test)]
impl WorkspacePickerHost {
    pub(crate) fn set_pending_for_test(&mut self, intent: WorkspacePick, dialog: PendingDialog) {
        self.pending = Some((intent, dialog));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_answer_clears_before_the_caller_can_dispatch() {
        for choice in [None, Some(PathBuf::from("chosen.qws.toml"))] {
            let mut host = WorkspacePickerHost::default();
            let (sender, dialog) = PendingDialog::channel();
            host.set_pending_for_test(WorkspacePick::Import, dialog);
            sender.send(choice.clone()).unwrap();
            let outcome = host.poll();
            assert!(!host.is_open());
            match (outcome, choice) {
                (PickerOutcome::Cancelled, None) => {}
                (
                    PickerOutcome::Chosen {
                        intent: WorkspacePick::Import,
                        path,
                    },
                    Some(expected),
                ) => assert_eq!(path, expected),
                _ => panic!("the terminal outcome preserves the original answer"),
            }
            assert!(matches!(host.poll(), PickerOutcome::Idle));
        }
        let mut host = WorkspacePickerHost::default();
        let (sender, dialog) = PendingDialog::channel();
        host.set_pending_for_test(WorkspacePick::Export, dialog);
        drop(sender);
        assert!(matches!(host.poll(), PickerOutcome::Lost));
        assert!(!host.is_open());
    }
}
