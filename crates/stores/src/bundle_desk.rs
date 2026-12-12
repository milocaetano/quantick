//! The workspace file's export and import as the window runs them: which desk
//! write, flush, reload and note happens when, around the bundle transaction.
//!
//! Contract: [`export`] and [`import`] own the order; the window implements
//! [`CockpitDesk`] and executes each step with the code it already had. The
//! [`bundle`](crate::bundle) module owns what goes in the file and whether a
//! file may be opened; this module owns what the running cockpit does around
//! that, and logs it under `quantick::app` with the codes the window always
//! used.

use std::path::Path;

use crate::bundle::{self, StorePath};
use crate::home::CockpitStore;

/// The running cockpit, as the export and import sequences drive it.
pub trait CockpitDesk {
    /// Write the desk (the workspace file) now; `reason` names the write. A
    /// failed write is the desk's to report: the sequence carries on.
    fn save_workspace(&mut self, reason: &'static str);
    /// Write the layouts the debounce still holds.
    fn flush_layouts(&mut self);
    /// Write every other store still only in memory, and answer what the
    /// bundle will still leave out of the per-asset bubble settings, if
    /// anything (empty when nothing).
    fn flush_stores(&mut self) -> String;
    /// Read one store back into the running cockpit after an import wrote
    /// it; `imported` names the bundle sections the import installed.
    fn reload(&mut self, step: ReloadStep, imported: &[&str]);
    /// Put `path` at the top of the recent-workspaces list.
    fn visit_recent(&mut self, path: &Path);
    /// Show the trader one status-bar note.
    fn note(&mut self, message: String);
}

/// One store an import reads back into the running cockpit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReloadStep {
    Alerts,
    Symbols,
    DrawingPresets,
    Footprint,
    ChartSettings,
    IndicatorPresets,
    Book,
    /// The tab strip, restored from the imported desk.
    Tabs,
    ChartLayers,
    /// The per-asset bubble settings, and every open tab wearing them.
    BubbleAssets,
    /// Every pane stripped and re-seeded from the imported layouts file.
    Layouts,
}

/// The order an import reloads in. The tabs come before the chart layers and
/// the bubble settings: the restore adds each indicator to the pane focused
/// right now, so the tabs must already be the imported ones, or a trader's
/// imported indicators land on the tab they happened to be looking at. The
/// layouts come last, once the tabs are the imported ones.
pub const RELOAD_ORDER: &[ReloadStep] = &[
    ReloadStep::Alerts,
    ReloadStep::Symbols,
    ReloadStep::DrawingPresets,
    ReloadStep::Footprint,
    ReloadStep::ChartSettings,
    ReloadStep::IndicatorPresets,
    ReloadStep::Book,
    ReloadStep::Tabs,
    ReloadStep::ChartLayers,
    ReloadStep::BubbleAssets,
    ReloadStep::Layouts,
];

/// Export the whole cockpit to `path`, and say what happened.
pub fn export(
    desk: &mut impl CockpitDesk,
    path: &Path,
    stores: &[CockpitStore],
    paths: StorePath<'_>,
) {
    // Here rather than before the dialog: these writes are how the bundle
    // comes to describe the screen instead of the last flush, and doing them
    // up front meant a trader who pressed Cancel had still silently redefined
    // what the app opens on. It also keeps the harness hook on exactly the
    // menu's path. The layouts are written debounced, off the frame
    // path; an export is the one moment worth paying that immediately.
    desk.save_workspace("export");
    desk.flush_layouts();
    let caveat = desk.flush_stores();
    let outcome = bundle::capture(&bundle::recent_label(path), stores, paths)
        .and_then(|captured| bundle::write(path, &captured).map(|()| captured.len()));
    match outcome {
        Ok(stores) => {
            desk.visit_recent(path);
            desk.save_workspace("export_recent");
            tracing::info!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "WORKSPACE_EXPORTED",
                path = %path.display(),
                stores,
                left_out = caveat.as_str(),
                action = "workspace_written",
                "workspace exported"
            );
            desk.note(bundle::exported_note(path, stores, &caveat));
        }
        Err(error) => {
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "WORKSPACE_EXPORT_FAILED",
                path = %path.display(),
                %error,
                action = "workspace_not_written",
                "could not export the workspace"
            );
            desk.note(bundle::not_exported_note(&error.to_string()));
        }
    }
}

/// Open the workspace file at `path` over the running cockpit.
///
/// Refused whole or applied whole: [`bundle::apply`] checks every section
/// before writing any, so a bad file leaves the screen exactly as it was and
/// says why. What reaches the disk is then read back into the running
/// cockpit, because a cockpit that only changed on disk would be overwritten
/// by this session's own save on exit.
pub fn import(
    desk: &mut impl CockpitDesk,
    path: &Path,
    stores: &[CockpitStore],
    paths: StorePath<'_>,
) {
    // What the debounce still holds is written first, or a bundle with no
    // layouts section would reload a file a second behind the screen.
    desk.flush_layouts();
    let outcome = bundle::read(path).and_then(|read| bundle::apply(&read, stores, paths));
    match outcome {
        Ok(written) => {
            for &step in RELOAD_ORDER {
                desk.reload(step, &written);
            }
            desk.visit_recent(path);
            // The recent list lives in the desk file the import just
            // replaced, so it is written back after the reload — otherwise
            // opening a file would forget that it was opened.
            desk.save_workspace("import_recent");
            let stores = written.len();
            tracing::info!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "WORKSPACE_IMPORTED",
                path = %path.display(),
                stores,
                action = "cockpit_replaced",
                "workspace imported"
            );
            desk.note(bundle::imported_note(path, stores));
        }
        Err(error) => {
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "WORKSPACE_IMPORT_REFUSED",
                path = %path.display(),
                %error,
                action = "cockpit_unchanged",
                "workspace refused"
            );
            desk.note(bundle::not_opened_note(&error.to_string()));
        }
    }
}
