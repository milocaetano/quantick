use super::*;
use crate::test_support::{FakeAccess, FakeWindow, NoDesk};
use crate::trade::{PaperOwner, TradeDesk};
use quantick_paper::report::session_edit::{
    JournalEdit, JournalEditOutcome, JournalScope, SessionEditError,
};
use quantick_session::paper::SharedChange;
use std::path::PathBuf;

/// A window whose export answers what the test sets.
struct ExportWindow(Result<(PathBuf, usize), ExportRefusal>);

impl crate::lend::WorkspaceLender for ExportWindow {
    type Calls<'a> = &'a mut Self;
    fn calls(&mut self) -> &mut Self {
        self
    }
}

impl PaperOwner for ExportWindow {
    fn active_desk(&self) -> Option<&dyn TradeDesk> {
        None
    }
    fn active_desk_mut(&mut self) -> Option<&mut dyn TradeDesk> {
        None
    }
    fn persist(&mut self, _change: SharedChange) {}
    fn journal_scope(&self) -> JournalScope {
        NoDesk.journal_scope()
    }
    fn journal_timezone(&self) -> quantick_engine::civil::TzOffset {
        NoDesk.journal_timezone()
    }
    fn edit_journal(&mut self, edit: &JournalEdit) -> Result<JournalEditOutcome, SessionEditError> {
        NoDesk.edit_journal(edit)
    }
    fn export_journal(&mut self) -> Result<(PathBuf, usize), ExportRefusal> {
        self.0.clone()
    }
}

fn export(window: &mut ExportWindow) -> Result<serde_json::Value, ControlError> {
    crate::call::handler::<JournalExportInput, _, FakeAccess>()(
        window,
        &mut FakeAccess::with_budget(0),
        &FakeWindow::assistant(),
        &serde_json::json!({}),
    )
}

fn code(error: &ControlError) -> Option<&str> {
    error.context.details.as_ref()?["code"].as_str()
}

#[test]
fn a_finished_export_answers_its_path_and_count() {
    let path = PathBuf::from("trades").join("export.csv");
    let answer = export(&mut ExportWindow(Ok((path.clone(), 3)))).expect("the export lands");
    assert_eq!(answer["path"], path.display().to_string());
    assert_eq!(answer["count"], 3);
}

#[test]
fn an_export_already_running_is_refused() {
    let error = export(&mut ExportWindow(Err(ExportRefusal::Running))).unwrap_err();
    assert_eq!(code(&error), Some("export_running"));
}

#[test]
fn nothing_to_export_is_refused() {
    let error = export(&mut ExportWindow(Err(ExportRefusal::Nothing))).unwrap_err();
    assert_eq!(code(&error), Some("nothing_to_export"));
}

#[test]
fn the_call_docks_as_a_write() {
    let mut registry =
        quantick_control_host::actions::ActionRegistry::<ExportWindow, FakeAccess>::new();
    crate::trade::register(&mut registry).expect("the family docks");
    let action = registry.lookup(EXPORT_CAPABILITY_ID, 1).expect("docked");
    assert!(!action.descriptor.read_only);
}
