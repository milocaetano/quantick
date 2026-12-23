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
        id: "copy.pine".into(),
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
    assert!(state.dirty);
    state
        .dispatch(&mut library, ScriptEditorAction::Save)
        .unwrap();
    assert_eq!(library.saves, 0);
    assert!(!state.dirty);
    assert!(
        !state.source_edit_pending(),
        "its completion publishes nothing"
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
        ("ema.pine", &taken[..1], "ema-copy.pine"),
        ("my ema.v2.é.PINE", &taken[..0], "my-ema-v2---copy.pine"),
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
