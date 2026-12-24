use super::*;
use crate::Model as _;
use quantick_stores::script_library::{ScriptEntry, ScriptLibraryPort};

#[derive(Default)]
struct Library {
    saved: Vec<ScriptDocument>,
    fail: bool,
}
impl ScriptLibraryPort for Library {
    fn list(&self) -> &[ScriptEntry] {
        &[]
    }
    fn read(&self, id: &str) -> Result<ScriptDocument, quantick_stores::StoreError> {
        if id == "missing" {
            return Err(quantick_stores::StoreError::invalid("no such script"));
        }
        Ok(ScriptDocument {
            id: id.into(),
            title: id.into(),
            source: "plot(close)".into(),
            read_only: id == "builtin",
        })
    }
    fn copy(&mut self, _: &str, id: &str) -> Result<ScriptDocument, quantick_stores::StoreError> {
        self.read(id)
    }
    fn save(&mut self, document: &ScriptDocument) -> Result<(), quantick_stores::StoreError> {
        if self.fail {
            return Err(quantick_stores::StoreError::invalid("save refused"));
        }
        self.saved.push(document.clone());
        Ok(())
    }
}
fn action(state: &mut State, library: &mut Library, action: ScriptEditorAction) -> Vec<Effect> {
    let mut effects = Model::update(state, Intent::Action(action));
    assert!(state.editor.is_none());
    let Effect::Dispatch { mut editor, action } = effects.pop().unwrap() else {
        panic!("dispatch")
    };
    let result = editor
        .dispatch(library, action)
        .map_err(|error| error.to_string().into());
    let effects = Model::update(state, Intent::ActionSettled { editor, result });
    assert!(
        state.editor.is_some(),
        "both success and refusal restore ownership"
    );
    effects
}
fn open(state: &mut State, library: &mut Library) {
    assert!(matches!(
        action(
            state,
            library,
            ScriptEditorAction::Open { id: "copy".into() }
        )
        .as_slice(),
        [Effect::ActionResult(Ok(Some(_)))]
    ));
}
fn edit(state: &mut State, library: &mut Library) {
    action(
        state,
        library,
        ScriptEditorAction::ReplaceSource {
            source: "plot(close * 4)".into(),
        },
    );
}
fn due(state: &mut State, at: u64) -> (u64, ScriptDocument, bool) {
    assert!(Model::update(state, Intent::Tick(at)).is_empty());
    assert!(Model::update(state, Intent::Tick(at + 349)).is_empty());
    match Model::update(state, Intent::Tick(at + 350)).pop().unwrap() {
        Effect::Save { revision, document } => (revision, document, true),
        Effect::Validate { revision, document } => (revision, document, false),
        other => panic!("unexpected {other:?}"),
    }
}
fn spec(name: &str) -> InputSpec {
    InputSpec::Int {
        name: name.into(),
        title: name.into(),
        default: 9,
        min: None,
        max: None,
        step: None,
        options: vec![],
    }
}
fn complete(
    state: &mut State,
    revision: u64,
    document: ScriptDocument,
    error: Option<&str>,
) -> Vec<Effect> {
    Model::update(
        state,
        Intent::Completed {
            revision,
            document,
            error: error.map(str::to_owned),
            declared: Declared {
                inputs: vec![spec("length")],
                strategy: false,
            },
            found: Found::default(),
        },
    )
}

/// C17: orchestration previously asserted through QuantickApp now uses intents.
#[test]
fn migration_preserves_state_and_effects() {
    let (mut state, mut library) = (State::default(), Library::default());
    open(&mut state, &mut library);
    assert!(!state.editor().inputs_ready(&[spec("length")]));
    let (revision, document, save) = due(&mut state, 0);
    assert!(!save);
    assert!(
        complete(&mut state, revision, document, None).is_empty(),
        "read validation does not publish"
    );
    assert!(state.editor().inputs_ready(&[spec("length")]));
    edit(&mut state, &mut library);
    assert!(!state.editor().inputs_ready(&[spec("length")]));
    let (revision, document, save) = due(&mut state, 1000);
    assert!(save);
    let effects = Model::update(
        &mut state,
        Intent::Saved {
            revision,
            document: document.clone(),
            result: Ok(()),
        },
    );
    assert_eq!(
        effects,
        vec![
            Effect::ObserveSaved(document.clone()),
            Effect::Validate {
                revision,
                document: document.clone()
            }
        ]
    );
    assert!(
        Model::update(&mut state, Intent::Tick(9000)).is_empty(),
        "one outstanding compile"
    );
    assert_eq!(
        complete(&mut state, revision, document.clone(), None),
        vec![Effect::Publish(document)]
    );
    assert!(state.editor().inputs_ready(&[spec("length")]));
    assert!(!state.editor().inputs_ready(&[spec("other")]));
}

#[test]
fn stale_completion_and_disconnect_preserve_newer_edit() {
    for failure in [None, Some("invalid"), Some("disconnect")] {
        let (mut state, mut library) = (State::default(), Library::default());
        open(&mut state, &mut library);
        let (revision, document, _) = due(&mut state, 0);
        open(&mut state, &mut library);
        assert!(!state.editor().compiling, "reopen resets domain flags");
        assert!(
            Model::update(&mut state, Intent::Tick(1000)).is_empty(),
            "old receiver still occupies validation"
        );
        edit(&mut state, &mut library);
        let effects = if failure == Some("disconnect") {
            Model::update(
                &mut state,
                Intent::Failed {
                    revision,
                    error: "source validation worker stopped".into(),
                },
            )
        } else {
            complete(&mut state, revision, document, failure)
        };
        assert!(effects.is_empty());
        let editor = state.editor();
        assert!(editor.dirty && editor.source_edit_pending() && editor.validation_pending());
        assert!(editor.diagnostics.is_none());
        assert_eq!(editor.document.as_ref().unwrap().source, "plot(close * 4)");
        assert!(matches!(
            action(&mut state, &mut library, ScriptEditorAction::Close).as_slice(),
            [Effect::ActionResult(Err(_))]
        ));
        let (revision, document, save) = due(&mut state, 2000);
        assert!(save);
        assert_eq!(
            complete(&mut state, revision, document.clone(), None),
            vec![Effect::Publish(document)]
        );
    }
}

#[test]
fn manual_save_and_failure_recovery_preserve_publication_boundary() {
    let (mut state, mut library) = (State::default(), Library::default());
    open(&mut state, &mut library);
    edit(&mut state, &mut library);
    let (revision, document, _) = due(&mut state, 0);
    assert!(
        Model::update(
            &mut state,
            Intent::Saved {
                revision,
                document,
                result: Err("disk unavailable".into())
            }
        )
        .is_empty()
    );
    assert!(state.editor().dirty);
    assert_eq!(
        state.editor().diagnostics.as_deref(),
        Some("disk unavailable")
    );
    library.fail = true;
    assert!(matches!(
        action(&mut state, &mut library, ScriptEditorAction::Save).as_slice(),
        [Effect::ActionResult(Err(_))]
    ));
    assert!(state.editor().dirty);
    library.fail = false;
    assert!(matches!(
        action(&mut state, &mut library, ScriptEditorAction::Save).as_slice(),
        [Effect::ObserveSaved(_), Effect::ActionResult(Ok(_))]
    ));
    assert_eq!(library.saved.len(), 1);
    assert!(state.editor().source_edit_pending() && state.editor().validation_pending());
    assert!(!state.editor().dirty);
    let (revision, document, save) = due(&mut state, 1000);
    assert!(!save);
    assert!(complete(&mut state, revision, document, Some("JS_THROWN")).is_empty());
    assert!(!state.editor().inputs_ready(&[spec("length")]));
    action(
        &mut state,
        &mut library,
        ScriptEditorAction::ReplaceSource {
            source: "plot(high)".into(),
        },
    );
    let (revision, document, _) = due(&mut state, 2000);
    assert_eq!(
        complete(&mut state, revision, document.clone(), None),
        vec![Effect::Publish(document)]
    );
}

#[test]
fn reopened_validation_and_clean_save_cannot_publish_old_read_snapshot() {
    let (mut state, mut library) = (State::default(), Library::default());
    open(&mut state, &mut library);
    let (old, document, _) = due(&mut state, 0);
    assert!(complete(&mut state, old, document.clone(), None).is_empty());
    open(&mut state, &mut library);
    assert!(!state.editor().inputs_ready(&[spec("length")]));
    assert!(complete(&mut state, old, document, None).is_empty());
    assert!(!state.editor().inputs_ready(&[spec("length")]));
    assert!(matches!(
        action(&mut state, &mut library, ScriptEditorAction::Save).as_slice(),
        [Effect::ActionResult(Ok(_))]
    ));
    assert!(library.saved.is_empty());
    let (revision, document, _) = due(&mut state, 1000);
    assert!(complete(&mut state, revision, document, None).is_empty());
    assert!(state.editor().inputs_ready(&[spec("length")]));
}

#[test]
fn current_disconnect_and_start_failure_are_errors_without_publication() {
    for error in [
        "source validation worker stopped",
        "cannot validate source: unavailable",
    ] {
        let (mut state, mut library) = (State::default(), Library::default());
        open(&mut state, &mut library);
        let (revision, _, _) = due(&mut state, 0);
        assert!(
            Model::update(
                &mut state,
                Intent::Failed {
                    revision,
                    error: error.into()
                }
            )
            .is_empty()
        );
        assert_eq!(state.editor().diagnostics.as_deref(), Some(error));
        assert!(!state.editor().validation_pending());
    }
}

#[test]
fn the_panel_runs_copies_and_closes_as_the_hand() {
    let (mut state, mut library) = (State::default(), Library::default());
    let run = || Intent::Run {
        source: "plot(open)".into(),
    };
    assert!(
        Model::update(&mut state, run()).is_empty(),
        "nothing open, nothing runs"
    );
    let id = "copy.js".to_owned();
    action(&mut state, &mut library, ScriptEditorAction::Open { id });
    let document = state.editor().document.clone().unwrap();
    assert_eq!(state.status(), "Checking source…");
    assert_eq!(
        Model::update(&mut state, run()),
        [],
        "its kind is not known"
    );
    assert!(!state.run_due());
    let (revision, checked, _) = due(&mut state, 0);
    complete(&mut state, revision, checked, None);
    assert!(state.run_due(), "the check the run waited for ended");
    let copy = EditorOperation::Copy {
        id: "copy.js".into(),
        new_id: "copy-copy.js".into(),
    };
    let new_id = "copy-copy.js".to_owned();
    for (intent, call) in [
        (run(), run_by_hand(&document, "plot(open)", false)),
        (Intent::MakeCopy { new_id }, vec![by_hand(copy)]),
        (Intent::Close, vec![by_hand(EditorOperation::Close)]),
    ] {
        let name = format!("{intent:?}");
        assert_eq!(
            Model::update(&mut state, intent),
            [Effect::Hand(call)],
            "{name}"
        );
    }
    assert!(!state.run_due());
    // A validated draft on file already is run and saved again all the same.
    let source = document.source.clone();
    let save = run_by_hand(&document, &source, false);
    assert_eq!(save[0].id, "script.save");
    let ran = Model::update(&mut state, Intent::Run { source });
    assert_eq!(ran, [Effect::Hand(save)]);
    assert!(Model::update(&mut state, Intent::ToggleMaximized).is_empty());
    assert_eq!(state.width(900.0), (900.0, 900.0..=900.0));
    state.maximized = false;
    assert_eq!(state.width(900.0), (520.0, 320.0..=580.0));
    assert_eq!(state.width(400.0), (320.0, 320.0..=320.0));
}

#[test]
fn typing_is_checked_but_never_saved_or_applied() {
    let (mut state, mut library) = (State::default(), Library::default());
    open(&mut state, &mut library);
    assert_eq!(state.notice(), None);
    let source = "plot(high)".to_owned();
    action(
        &mut state,
        &mut library,
        ScriptEditorAction::Type { source },
    );
    let (revision, document, save) = due(&mut state, 0);
    assert!(!save, "only Run writes");
    assert!(complete(&mut state, revision, document, None).is_empty());
    assert!(state.editor().dirty && !state.editor().validation_pending());
    assert_eq!(state.footer(0), "Run saves and applies this source.");
    assert_eq!(
        state.notice(),
        Some(("Edits not saved.", Some("Discard edits")))
    );
    let close = action(&mut state, &mut library, ScriptEditorAction::Close);
    assert!(matches!(close.as_slice(), [Effect::ActionResult(Err(_))]));

    let source = "plot(close)".to_owned();
    let discard = by_hand(EditorOperation::ReplaceSource {
        source: source.clone(),
    });
    let asked = Model::update(&mut state, Intent::Discard);
    assert_eq!(asked, [Effect::Hand(vec![discard])]);
    let discard = ScriptEditorAction::ReplaceSource { source };
    action(&mut state, &mut library, discard);
    assert_eq!(state.notice(), None);
    action(&mut state, &mut library, ScriptEditorAction::Close);
    assert!(state.editor().document.is_none() && library.saved.is_empty());
}

#[test]
fn the_footer_counts_the_charts_that_kept_the_old_version() {
    let (mut state, mut library) = (State::default(), Library::default());
    open(&mut state, &mut library);
    let (revision, document, _) = due(&mut state, 0);
    complete(&mut state, revision, document, None);
    for (kept, footer) in [
        (0, "Saved."),
        (1, "Saved. 1 chart kept the old version."),
        (3, "Saved. 3 charts kept the old version."),
    ] {
        assert_eq!(state.footer(kept), footer);
    }
}

#[test]
fn a_save_that_writes_nothing_leaves_the_file_change_to_the_watcher() {
    let (mut state, mut library) = (State::default(), Library::default());
    open(&mut state, &mut library);
    edit(&mut state, &mut library);
    // Back to what the file holds.
    let source = "plot(close)".into();
    let replace = ScriptEditorAction::ReplaceSource { source };
    action(&mut state, &mut library, replace);
    let effects = action(&mut state, &mut library, ScriptEditorAction::Save);
    assert!(matches!(effects.as_slice(), [Effect::ActionResult(Ok(_))]));
    assert!(library.saved.is_empty());
}
#[test]
fn the_panel_takes_the_keys_only_while_it_is_where_the_trader_is() {
    for (on_screen, focus, over, covered, owns) in [
        (true, Some(true), false, false, true),
        (true, Some(false), true, false, false),
        (true, None, true, false, true),
        (true, None, true, true, false),
        (true, None, false, false, false),
        (false, Some(true), true, false, false),
    ] {
        assert_eq!(owns_keys(on_screen, focus, over, covered), owns);
    }
}

/// A strategy is saved by the editor and added to the chart: `script.save`
/// keeps one in the strategy library. A refused check forgets nothing.
#[test]
fn a_strategy_runs_and_saves_to_quit_from_its_own_file() {
    let (mut state, mut library) = (State::default(), Library::default());
    open(&mut state, &mut library);
    assert_eq!(state.save_to_quit(), [], "nothing is unsaved");
    let source = "strategy".to_owned();
    let typed = ScriptEditorAction::Type { source };
    action(&mut state, &mut library, typed);
    let ids = |calls: &[Invoke]| calls.iter().map(|call| call.id).collect::<Vec<_>>();
    assert_eq!(ids(&state.save_to_quit()), ["script.save"]);
    assert_eq!(state.save_to_quit()[0].input["attach"], false);
    for error in [None, Some("line 1".to_owned())] {
        let (revision, document, _) = due(&mut state, 1000);
        let declared = Declared {
            inputs: vec![],
            strategy: error.is_none(),
        };
        let checked = Intent::Completed {
            revision,
            document,
            error,
            declared,
            found: Found::default(),
        };
        Model::update(&mut state, checked);
        let source = "strategy".to_owned();
        let ran = Model::update(&mut state, Intent::Run { source });
        let [Effect::Hand(calls)] = &ran[..] else {
            panic!("{ran:?}")
        };
        assert_eq!(ids(calls), ["indicator.library.edit"; 3]);
        let source = "strategy 2".to_owned();
        let typed = ScriptEditorAction::Type { source };
        action(&mut state, &mut library, typed);
        assert_eq!(ids(&state.save_to_quit()), ["indicator.library.edit"; 2]);
    }
}

/// An open or a copy the library refuses, or one over unsaved edits, leaves the
/// script that stays open as it was: its kind, a Run that waits for its check
/// and the time its file was last seen.
#[test]
fn a_refused_open_or_copy_leaves_the_open_script_s_run_and_save() {
    let ids = |calls: &[Invoke]| calls.iter().map(|call| call.id).collect::<Vec<_>>();
    let missing = || ScriptEditorAction::Open {
        id: "missing".into(),
    };
    let copy = || ScriptEditorAction::Copy {
        id: "copy".into(),
        new_id: "missing".into(),
    };
    for (strategy, ran, saved) in [
        (false, &["script.save"][..], &["script.save"][..]),
        (
            true,
            &["indicator.library.edit"; 3],
            &["indicator.library.edit"; 2],
        ),
    ] {
        for (refused, waits) in [
            (missing(), true),
            (copy(), true),
            (missing(), false),
            (copy(), false),
        ] {
            let name = format!("strategy {strategy}, {refused:?}, waits {waits}");
            let (mut state, mut library) = (State::default(), Library::default());
            open(&mut state, &mut library);
            let source = "plot(close)".to_owned();
            let run = || Intent::Run {
                source: source.clone(),
            };
            let at = SystemTime::UNIX_EPOCH;
            let seen = Intent::OnFile {
                modified: at,
                source: source.clone(),
            };
            Model::update(&mut state, seen);
            if waits {
                assert_eq!(Model::update(&mut state, run()), [], "{name}");
            }
            let (revision, document, _) = due(&mut state, 0);
            let mut refuse = Some(refused);
            if waits {
                action(&mut state, &mut library, refuse.take().unwrap());
            }
            let inputs = vec![];
            let checked = Intent::Completed {
                revision,
                document,
                error: None,
                declared: Declared { inputs, strategy },
                found: Found::default(),
            };
            Model::update(&mut state, checked);
            if let Some(refused) = refuse {
                let answer = action(&mut state, &mut library, refused);
                let [Effect::ActionResult(Err(_))] = &answer[..] else {
                    panic!("{name}: {answer:?}")
                };
            }
            assert_eq!(state.run_due(), waits, "{name}");
            let calls = Model::update(&mut state, run());
            let [Effect::Hand(calls)] = &calls[..] else {
                panic!("{name}: {calls:?}")
            };
            assert_eq!(ids(calls), ran, "{name}");
            let looked = Model::update(&mut state, Intent::Look(Some(LOOK_EVERY_MS)));
            let [Effect::Look { seen, .. }] = &looked[..] else {
                panic!("{name}: {looked:?}")
            };
            assert_eq!(*seen, Some(at), "{name}");

            let source = "plot(high)".to_owned();
            let typed = ScriptEditorAction::Type { source };
            action(&mut state, &mut library, typed);
            // Refused for the unsaved edits, though the library has it.
            let other = ScriptEditorAction::Open { id: "other".into() };
            let answer = action(&mut state, &mut library, other);
            assert!(matches!(&answer[..], [Effect::ActionResult(Err(_))]));
            assert_eq!(ids(&state.save_to_quit()), saved, "{name}");
        }
    }
}

#[test]
fn a_current_check_lists_its_problems_and_a_stale_one_is_dropped() {
    use quantick_script_lint::{Diagnostic, Severity};
    let (mut state, mut library) = (State::default(), Library::default());
    open(&mut state, &mut library);
    let (revision, document, _) = due(&mut state, 0);
    let warning = Diagnostic {
        line: 1,
        column: 6,
        end_line: 1,
        end_column: 11,
        severity: Severity::Warning,
        message: "old".into(),
    };
    let checked = |revision, document, error: Option<&str>, lint| Intent::Completed {
        revision,
        document,
        error: error.map(str::to_owned),
        declared: Declared::default(),
        found: Found {
            lint,
            error_line: Some(1),
        },
    };
    let error = "JS_THROWN line 1: no";
    Model::update(
        &mut state,
        checked(revision, document.clone(), Some(error), vec![warning]),
    );
    let rows: Vec<_> = (state.problems().rows().iter())
        .map(|row| &row.text[..])
        .collect();
    assert_eq!(rows, ["1:6 old", error], "the load error after the lint");
    assert_eq!(
        state.problems().caret(1, "plot(close)"),
        Some(0..0),
        "at its line"
    );
    assert_eq!(
        state.problems().marks("plot(close)"),
        [(5..10, Severity::Warning)]
    );
    assert!(state.footer(0).starts_with("1 error, 1 warning. "));

    action(
        &mut state,
        &mut library,
        ScriptEditorAction::Type {
            source: "plot(open)".into(),
        },
    );
    assert!(
        state.problems().marks("plot(open)").is_empty(),
        "newer text, no underline"
    );
    assert_eq!(
        state.problems().rows().len(),
        2,
        "the rows wait for the new check"
    );
    Model::update(&mut state, checked(revision, document, None, vec![]));
    assert_eq!(
        state.problems().rows().len(),
        2,
        "a stale result is dropped"
    );
    let (revision, document, _) = due(&mut state, 1000);
    Model::update(&mut state, checked(revision, document, None, vec![]));
    assert!(state.problems().rows().is_empty());
}
