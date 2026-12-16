//! The workspace file dialogs: what each shows and what its answer is for.
use quantick_platform::dialog::{DialogKind, DialogRequest, DialogSlot};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WorkspacePick {
    Export,
    Import,
}

/// The one workspace dialog in flight, and which of the two it is.
pub(crate) type WorkspacePicker = DialogSlot<WorkspacePick>;

pub(crate) fn open_export(
    picker: &mut WorkspacePicker,
    symbol: &str,
    spec: &crate::state::BarConfiguration,
) {
    if picker.is_open() {
        return;
    }
    let suggested = format!("{} {}", symbol, spec.to_config_string());
    open(picker, WorkspacePick::Export, Some(&suggested));
}

pub(crate) fn open_import(picker: &mut WorkspacePicker) {
    open(picker, WorkspacePick::Import, None);
}

fn open(picker: &mut WorkspacePicker, intent: WorkspacePick, suggested: Option<&str>) {
    if picker.is_open() {
        return;
    }
    let start_dir =
        crate::store_home::home().map(|home| home.join(quantick_stores::bundle::BUNDLE_DIR));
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
