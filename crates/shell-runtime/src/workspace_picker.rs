//! The workspace file dialogs: what each shows and what its answer is for.
use quantick_platform::dialog::{DialogKind, DialogRequest, DialogSlot};
use std::path::PathBuf;

/// What a workspace file dialog's answer is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspacePick {
    /// Save the open workspace to a file.
    Export,
    /// Open a workspace file.
    Import,
}

/// The one workspace dialog in flight, and which of the two it is.
pub type WorkspacePicker = DialogSlot<WorkspacePick>;

/// Open the export dialog, suggesting a file named for `symbol` and `spec`.
///
/// `home` resolves the cockpit home, asked only when a dialog opens; the
/// dialog starts in its bundle folder.
pub fn open_export(
    picker: &mut WorkspacePicker,
    home: impl FnOnce() -> Option<PathBuf>,
    symbol: &str,
    spec: &quantick_chart::state::BarConfiguration,
) {
    if picker.is_open() {
        return;
    }
    let suggested = format!("{} {}", symbol, spec.to_config_string());
    open(picker, home, WorkspacePick::Export, Some(&suggested));
}

/// Open the import dialog, starting in the bundle folder of the home `home`
/// resolves, asked only when a dialog opens.
pub fn open_import(picker: &mut WorkspacePicker, home: impl FnOnce() -> Option<PathBuf>) {
    open(picker, home, WorkspacePick::Import, None);
}

fn open(
    picker: &mut WorkspacePicker,
    home: impl FnOnce() -> Option<PathBuf>,
    intent: WorkspacePick,
    suggested: Option<&str>,
) {
    if picker.is_open() {
        return;
    }
    let start_dir = home().map(|home| home.join(quantick_stores::bundle::BUNDLE_DIR));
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
        file_name: suggested.map(quantick_stores::bundle::file_name_for),
    };
    picker.open(intent, request);
}
