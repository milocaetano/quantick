use super::*;
use crate::script_library::{ScriptEntry, ScriptOrigin};
use quantick_indicators::InputSpec;
fn spec(name: &str) -> InputSpec {
    InputSpec::Int {
        name: name.into(),
        title: name.into(),
        default: 9,
        min: Some(1),
        max: Some(30),
        step: None,
        options: vec![],
    }
}
fn document() -> ScriptDocument {
    ScriptDocument {
        id: "copy.js".into(),
        title: "Copy".into(),
        source: "plot(close)".into(),
        read_only: false,
    }
}
#[test]
fn readiness_requires_current_validation_and_stale_completion_cannot_replace_it() {
    let mut state = ScriptEditor::default();
    state.reset(Some(document()));
    let old = state.revision;
    assert!(
        state.validation_pending(),
        "an idle source open still needs validation frames"
    );
    assert!(!state.inputs_ready(&[spec("old")]));
    assert!(state.complete(old, None, vec![spec("old")]));
    assert!(state.inputs_ready(&[spec("old")]));
    assert!(!state.validation_pending());
    state.reset(Some(document()));
    assert!(!state.inputs_ready(&[spec("old")]));
    assert!(!state.complete(old, None, vec![spec("old")]));
    assert!(!state.inputs_ready(&[spec("old")]));
    assert!(state.complete(state.revision, None, vec![spec("new")]));
    assert!(!state.complete(old, None, vec![spec("old")]));
    assert!(state.inputs_ready(&[spec("new")]));
    assert!(!state.inputs_ready(&[spec("old")]));
}
struct SavePort {
    fail: bool,
    saves: usize,
}
impl ScriptLibraryPort for SavePort {
    fn list(&self) -> &[crate::script_library::ScriptEntry] {
        &[]
    }
    fn read(&self, _: &str) -> Result<ScriptDocument, StoreError> {
        Ok(document())
    }
    fn copy(&mut self, _: &str, _: &str) -> Result<ScriptDocument, StoreError> {
        Err(StoreError::invalid("not used"))
    }
    fn save(&mut self, _: &ScriptDocument) -> Result<(), StoreError> {
        self.saves += 1;
        if self.fail {
            Err(StoreError::invalid("disk full"))
        } else {
            Ok(())
        }
    }
}
#[test]
fn successful_manual_save_after_idle_save_failure_remains_publishable() {
    let mut library = SavePort {
        fail: true,
        saves: 0,
    };
    let mut state = ScriptEditor::default();
    state.reset(Some(document()));
    state
        .dispatch(
            &mut library,
            ScriptEditorAction::ReplaceSource {
                source: "plot(close * 2)".into(),
            },
        )
        .unwrap();
    assert!(state.due(0).is_none());
    let (revision, document) = state.due(350).unwrap();
    let error = library.save(&document).unwrap_err();
    // The adapter restores dirty after reporting its failed idle write.
    state.complete(revision, Some(error.to_string()), Vec::new());
    state.dirty = true;
    assert!(!state.source_edit_pending());
    library.fail = false;
    state
        .dispatch(&mut library, ScriptEditorAction::Save)
        .unwrap();
    assert!(!state.dirty);
    assert!(state.source_edit_pending());
    assert!(state.validation_pending());
    assert!(state.due(1000).is_none());
    let (revision, _) = state.due(1350).unwrap();
    assert!(
        state.source_edit_pending(),
        "the current completion must reload the saved source"
    );
    assert!(state.complete(revision, None, vec![spec("length")]));
    assert!(state.inputs_ready(&[spec("length")]));
    state
        .dispatch(&mut library, ScriptEditorAction::Save)
        .unwrap();
    assert_eq!(
        library.saves, 2,
        "a clean Save never writes an old read snapshot"
    );
}
#[test]
fn a_save_the_file_already_holds_writes_nothing_and_reloads_nothing() {
    let mut library = SavePort {
        fail: false,
        saves: 0,
    };
    let mut state = ScriptEditor::default();
    state.reset(Some(document()));
    let edit = |source: &str| ScriptEditorAction::ReplaceSource {
        source: source.into(),
    };
    state.dispatch(&mut library, edit("plot(open)")).unwrap();
    // `script.save` wrote the file the editor still calls unsaved.
    state.dispatch(&mut library, edit("plot(close)")).unwrap();
    state
        .dispatch(&mut library, ScriptEditorAction::Save)
        .unwrap();
    assert_eq!(library.saves, 0);
    assert!(!state.dirty);
    assert!(
        !state.dirty && state.validation_pending(),
        "back on the file's source"
    );
    assert!(state.validation_pending(), "the source is still checked");
}
#[test]
fn a_copy_takes_the_first_free_name() {
    let entry = |name: &str| ScriptEntry {
        name: name.into(),
        origin: ScriptOrigin::File(name.into()),
    };
    let taken = [entry("EMA-Copy.js"), entry("ema-copy-2.js")];
    for (id, held, expected) in [
        ("ema.js", &taken[..0], "ema-copy.js"),
        ("ema.js", &taken[..], "ema-copy-3.js"),
        ("my ema.v2.é.JS", &taken[..0], "my-ema-v2---copy.js"),
    ] {
        assert_eq!(copy_id(id, held), expected, "{id}");
    }
    let long = format!("{}.js", "a".repeat(200));
    let name = copy_id(&long, &[]);
    assert_eq!(name.len(), 128);
    assert!(name.ends_with("-copy.js"), "{name}");
}
#[test]
fn a_save_after_the_autosave_wrote_keeps_its_publish() {
    let mut library = SavePort {
        fail: false,
        saves: 0,
    };
    let mut state = ScriptEditor::default();
    state.reset(Some(document()));
    let edit = |source: &str| ScriptEditorAction::ReplaceSource {
        source: source.into(),
    };
    state.dispatch(&mut library, edit("plot(open)")).unwrap();
    state.dispatch(&mut library, edit("plot(close)")).unwrap();
    // The autosave is out writing and validating; the file holds the draft.
    assert!(state.due(0).is_none());
    assert!(state.due(DEBOUNCE_MS).is_some());
    state
        .dispatch(&mut library, ScriptEditorAction::Save)
        .unwrap();
    assert!(state.source_edit_pending(), "validation still publishes it");
}
#[test]
fn a_run_after_a_failed_autosave_checks_the_source_again() {
    let mut library = SavePort {
        fail: false,
        saves: 0,
    };
    let mut state = ScriptEditor::default();
    state.reset(Some(document()));
    let edit = |source: &str| ScriptEditorAction::ReplaceSource {
        source: source.into(),
    };
    state.dispatch(&mut library, edit("plot(open)")).unwrap();
    state.dispatch(&mut library, edit("plot(close)")).unwrap();
    assert!(state.due(0).is_none());
    let (revision, _) = state.due(DEBOUNCE_MS).unwrap();
    state.complete(revision, Some("disk is full".into()), vec![]);
    state.dirty = true;
    // `script.save` wrote the file since.
    state
        .dispatch(&mut library, ScriptEditorAction::Save)
        .unwrap();
    assert_eq!(state.diagnostics, None);
    assert!(state.validation_pending());
}

#[test]
fn an_outside_save_reaches_a_clean_draft_and_drops_its_old_check() {
    let mut state = ScriptEditor::default();
    state.reset(Some(document()));
    assert!(state.due(0).is_none());
    let (revision, _) = state.due(DEBOUNCE_MS).unwrap();
    state.follow("plot(high)".into());
    assert_eq!(state.text(), "plot(high)");
    assert_eq!(state.on_file(), "plot(high)");
    assert!(!state.dirty && !state.saved_elsewhere());
    let late = state.complete(revision, Some("old error".into()), vec![]);
    assert!(!late && state.diagnostics.is_none());
}
#[test]
fn an_outside_save_never_replaces_or_is_replaced_by_unsaved_edits() {
    let mut library = SavePort {
        fail: false,
        saves: 0,
    };
    for by_call in [false, true] {
        let mut state = ScriptEditor::default();
        state.reset(Some(document()));
        let source = "plot(open)".to_owned();
        let edit = if by_call {
            ScriptEditorAction::ReplaceSource { source }
        } else {
            ScriptEditorAction::Type { source }
        };
        state.dispatch(&mut library, edit).unwrap();
        state.follow("plot(high)".into());
        assert_eq!(state.text(), "plot(open)", "by call {by_call}");
        assert!(state.dirty && state.saved_elsewhere(), "by call {by_call}");
        assert!(state.due(0).is_none());
        assert!(state.due(DEBOUNCE_MS).is_some());
        assert!(!state.saves_when_idle(), "by call {by_call}");
        // The file's own source is the way back.
        let source = state.on_file().to_owned();
        let discard = ScriptEditorAction::ReplaceSource { source };
        state.dispatch(&mut library, discard).unwrap();
        assert!(!state.dirty && !state.saved_elsewhere());
        assert_eq!(state.text(), "plot(high)");
    }
}
/// A version the idle save wrote is still owed to the charts when typing
/// starts before its check ends; the typed text itself never reaches them.
#[test]
fn typing_over_an_idle_save_applies_only_what_is_on_file() {
    let mut library = SavePort {
        fail: false,
        saves: 0,
    };
    let mut state = ScriptEditor::default();
    state.reset(Some(document()));
    let source = "plot(open)".to_owned();
    let edit = ScriptEditorAction::ReplaceSource { source };
    state.dispatch(&mut library, edit).unwrap();
    assert!(state.due(0).is_none() && state.due(DEBOUNCE_MS).is_some());
    state.wrote("plot(open)".into());
    let typed = |source: &str| ScriptEditorAction::Type {
        source: source.into(),
    };
    state.dispatch(&mut library, typed("plot(low)")).unwrap();
    assert!(!state.publishes());
    assert!(state.complete(state.revision, None, vec![]));
    assert!(state.dirty && state.source_edit_pending());
    state.dispatch(&mut library, typed("plot(open)")).unwrap();
    assert!(!state.dirty && state.publishes());
}
#[test]
fn a_crlf_file_is_typed_in_lf_and_keeps_its_line_ends() {
    let mut library = SavePort {
        fail: false,
        saves: 0,
    };
    let mut state = ScriptEditor::default();
    let source = "a\r\nb\r\n".to_owned();
    state.reset(Some(ScriptDocument {
        source,
        ..document()
    }));
    assert_eq!(state.text(), "a\nb\n");
    for (typed, held, dirty) in [
        ("a\nbc\n", "a\r\nbc\r\n", true),
        ("a\nb\n", "a\r\nb\r\n", false),
    ] {
        let source = typed.to_owned();
        let edit = ScriptEditorAction::Type { source };
        let document = state.dispatch(&mut library, edit).unwrap().unwrap();
        assert_eq!((document.source.as_str(), state.dirty), (held, dirty));
    }
}
/// A file changed since it was last read is not written over unseen: the save
/// is refused once and the panel asks; the next one replaces it.
#[test]
fn a_save_over_a_change_nobody_saw_is_refused_once() {
    let mut library = SavePort {
        fail: false,
        saves: 0,
    };
    let mut state = ScriptEditor::default();
    state.reset(Some(ScriptDocument {
        source: "plot(low)".into(),
        ..document()
    }));
    let source = "plot(open)".to_owned();
    let typed = ScriptEditorAction::Type { source };
    state.dispatch(&mut library, typed).unwrap();
    // The port holds `plot(close)` by now.
    let refused = state.dispatch(&mut library, ScriptEditorAction::Save);
    assert!(refused.unwrap_err().to_string().contains("save again"));
    assert_eq!((library.saves, state.text().as_str()), (0, "plot(open)"));
    assert!(state.saved_elsewhere() && state.unsaved().is_some());
    state
        .dispatch(&mut library, ScriptEditorAction::Save)
        .unwrap();
    assert_eq!(library.saves, 1);
    assert!(!state.saved_elsewhere() && state.unsaved().is_none());
}
#[test]
fn discard_goes_back_to_the_file_and_close_asks_only_for_that() {
    let mut library = SavePort {
        fail: false,
        saves: 0,
    };
    let mut state = ScriptEditor::default();
    let discard = |state: &mut ScriptEditor, library: &mut SavePort| {
        state.dispatch(library, ScriptEditorAction::Discard)
    };
    assert!(
        discard(&mut state, &mut library).is_err(),
        "nothing is open"
    );
    state.reset(Some(document()));
    let source = "plot(open)".to_owned();
    let typed = ScriptEditorAction::Type { source };
    state.dispatch(&mut library, typed).unwrap();
    let refused = state.dispatch(&mut library, ScriptEditorAction::Close);
    assert!(refused.unwrap_err().to_string().contains("not saved yet"));
    assert_eq!(state.text(), "plot(open)");
    discard(&mut state, &mut library).unwrap();
    assert_eq!(state.text(), "plot(close)");
    assert!(state.validation_pending(), "closing waits for no check");
    state
        .dispatch(&mut library, ScriptEditorAction::Close)
        .unwrap();
    assert!(state.document.is_none() && library.saves == 0);
}
