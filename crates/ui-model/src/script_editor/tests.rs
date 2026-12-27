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
            source: (self.saved.iter().rfind(|saved| saved.id == id))
                .map_or_else(|| "plot(close)".into(), |saved| saved.source.clone()),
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
        [
            Effect::ObserveSaved(_),
            Effect::Publish(_),
            Effect::ActionResult(Ok(_))
        ]
    ));
    assert_eq!(library.saved.len(), 1);
    assert!(!state.editor().source_edit_pending() && state.editor().validation_pending());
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

/// The ids and actions of `calls`, as the hand sends them.
fn sent(effects: &[Effect]) -> Vec<&str> {
    let calls = effects.iter().flat_map(|effect| match effect {
        Effect::Hand(calls) => calls.as_slice(),
        other => panic!("{other:?}"),
    });
    let named = calls.map(|call| {
        assert_eq!(call.id, "indicator.library.edit");
        call.input["operation"]["action"].as_str().unwrap()
    });
    named.collect()
}
/// Make the panel's calls as the host does: a refusal ends them.
fn carry_out(state: &mut State, library: &mut Library, intent: Intent) {
    let effects = Model::update(state, intent);
    for call in sent(&effects) {
        let asked = match call {
            "save" => ScriptEditorAction::Save,
            "discard" => ScriptEditorAction::Discard,
            "close" => ScriptEditorAction::Close,
            other => panic!("{other}"),
        };
        let settled = action(state, library, asked);
        if matches!(settled.last(), Some(Effect::ActionResult(Err(_)))) {
            return;
        }
    }
}
fn typed(state: &mut State, library: &mut Library, source: &str) {
    let source = source.to_owned();
    action(state, library, ScriptEditorAction::Type { source });
}
/// The script open and checked, `source` typed over it, its check ended in
/// `error`.
fn typed_and_checked(source: &str, error: Option<&str>) -> (State, Library) {
    let (mut state, mut library) = (State::default(), Library::default());
    open(&mut state, &mut library);
    let (revision, document, _) = due(&mut state, 0);
    complete(&mut state, revision, document, None);
    typed(&mut state, &mut library, source);
    let (revision, document, save) = due(&mut state, 1000);
    assert!(!save, "typing is checked, never saved");
    let checked = complete(&mut state, revision, document, error);
    assert!(checked.is_empty(), "nor sent to a chart");
    (state, library)
}
const NOWHERE: Charts = on(0, 0, 0);
const ON_TWO: Charts = on(2, 0, 0);

const fn on(on: usize, kept_old: usize, stopped: usize) -> Charts {
    Charts {
        on,
        kept_old,
        stopped,
    }
}

/// Run saves, then adds the script once the check of the saved text is clean;
/// one that ends in an error adds nothing. A built-in is only added.
#[test]
fn run_saves_first_and_adds_only_a_script_whose_check_is_clean() {
    for error in [None, Some("line 1: no")] {
        let (mut state, mut library) = (State::default(), Library::default());
        assert!(
            Model::update(&mut state, Intent::Run).is_empty(),
            "nothing open"
        );
        open(&mut state, &mut library);
        typed(&mut state, &mut library, "plot(open)");
        carry_out(&mut state, &mut library, Intent::Run);
        assert_eq!(library.saved.last().unwrap().source, "plot(open)");
        assert!(!state.run_due(), "its check is out");
        let (revision, document, _) = due(&mut state, 0);
        complete(&mut state, revision, document, error);
        assert!(state.run_due());
        let after = Model::update(&mut state, Intent::Checked);
        let added: &[&str] = if error.is_none() {
            &["add_to_chart"]
        } else {
            &[]
        };
        assert_eq!(sent(&after), added);
        assert!(!state.run_due(), "once");
    }
    // An edit before that check ends: the check to come is of another text.
    let (mut state, mut library) = typed_and_checked("plot(open)", None);
    carry_out(&mut state, &mut library, Intent::Run);
    for source in ["plot(o)", "plot(op)"] {
        typed(&mut state, &mut library, source);
        assert!(state.footer(NOWHERE).ends_with("before its check ended."));
    }
    let (revision, document, _) = due(&mut state, 2000);
    complete(&mut state, revision, document, None);
    assert!(!state.run_due());
    carry_out(&mut state, &mut library, Intent::Run);
    assert!(!state.footer(NOWHERE).contains("Not added"), "run again");
    let (mut state, mut library) = (State::default(), Library::default());
    let id = "builtin".to_owned();
    action(&mut state, &mut library, ScriptEditorAction::Open { id });
    let ran = Model::update(&mut state, Intent::Run);
    assert_eq!(sent(&ran), ["add_to_chart"]);
    let (revision, document, _) = due(&mut state, 0);
    complete(&mut state, revision, document, None);
    assert!(!state.run_due());
    assert_eq!(state.footer(NOWHERE), "On no chart.");
    assert_eq!(state.footer(ON_TWO), "On 2 charts.");
}

#[test]
fn the_panel_copies_and_widens() {
    let (mut state, mut library) = (State::default(), Library::default());
    open(&mut state, &mut library);
    let new_id = "copy-copy.js".to_owned();
    let copied = Model::update(&mut state, Intent::MakeCopy { new_id });
    assert_eq!(sent(&copied), ["copy"]);
    assert!(Model::update(&mut state, Intent::ToggleMaximized).is_empty());
    assert_eq!(state.width(900.0), (900.0, 900.0..=900.0));
    state.maximized = false;
    assert_eq!(state.width(900.0), (520.0, 320.0..=580.0));
    assert_eq!(state.width(400.0), (320.0, 320.0..=320.0));
}

/// A save writes the text whatever its check says and sends it to its charts,
/// which keep what they draw when it is broken; the footer says which.
#[test]
fn a_save_writes_a_source_with_an_error_too() {
    for (error, footer, idle) in [
        (
            None,
            "Saved. 2 charts updated.",
            "Saved. Running on 2 charts.",
        ),
        (
            Some("line 1: no"),
            "Saved with 1 error. Charts keep the last version that worked.",
            "Saved with 1 error. Charts keep the last version that worked.",
        ),
    ] {
        let (mut state, mut library) = typed_and_checked("plot(missing)", error);
        let checked = if error.is_some() {
            "1 error."
        } else {
            "No errors."
        };
        assert_eq!(state.footer(ON_TWO), checked);
        assert_eq!(state.save_hover(ON_TWO), "Save. Updates 2 charts. (Ctrl+S)");
        carry_out(&mut state, &mut library, Intent::Save);
        assert_eq!(library.saved.last().unwrap().source, "plot(missing)");
        assert_eq!(state.save_hover(ON_TWO), "Nothing to save");
        assert_eq!(state.notice(), None);
        let (revision, document, _) = due(&mut state, 2000);
        let again = complete(&mut state, revision, document, error);
        assert!(again.is_empty(), "sent once");
        assert_eq!(state.footer(ON_TWO), footer);
        open(&mut state, &mut library);
        let (revision, document, _) = due(&mut state, 3000);
        assert_eq!(document.source, "plot(missing)", "open again, it is there");
        complete(&mut state, revision, document, error);
        assert_eq!(state.footer(ON_TWO), idle);
    }
}

/// A refused save keeps the text, unsaved, and says why; the next one tries
/// again.
#[test]
fn a_refused_save_keeps_the_text_and_says_why() {
    let (mut state, mut library) = typed_and_checked("plot(open)", None);
    library.fail = true;
    for intent in [Intent::Save, Intent::Run] {
        carry_out(&mut state, &mut library, intent);
        assert_eq!(state.editor().text(), "plot(open)");
        let refused = "Not saved: save refused".to_owned();
        assert_eq!(state.notice(), Some((refused, Some("Discard edits"))));
        assert!(!state.run_due());
    }
    library.fail = false;
    carry_out(&mut state, &mut library, Intent::Save);
    assert_eq!(library.saved.last().unwrap().source, "plot(open)");
    assert_eq!(state.notice(), None);
}

#[test]
fn discard_goes_back_to_the_file_and_says_how_to_undo_it() {
    let (mut state, mut library) = typed_and_checked("plot(open)", None);
    let unsaved = ("Edits not saved.".to_owned(), Some("Discard edits"));
    assert_eq!(state.notice(), Some(unsaved));
    carry_out(&mut state, &mut library, Intent::Discard);
    assert_eq!(state.editor().text(), "plot(close)");
    assert_eq!(state.notice(), None);
    let said = "Edits discarded. Ctrl+Z brings them back.";
    assert_eq!(state.footer(ON_TWO), said);
    // The undo step types the edits again.
    typed(&mut state, &mut library, "plot(open)");
    assert!(state.editor().dirty && library.saved.is_empty());
    assert_ne!(state.footer(ON_TWO), said);
}

/// With nothing unsaved × closes, a check of it still out or not, and what a
/// call saved while idle still reaches its charts.
#[test]
fn close_waits_for_no_check() {
    let (mut state, mut library) = (State::default(), Library::default());
    open(&mut state, &mut library);
    edit(&mut state, &mut library);
    let (revision, document, save) = due(&mut state, 0);
    assert!(save);
    let result = Ok(());
    let saved = document.clone();
    Model::update(
        &mut state,
        Intent::Saved {
            revision,
            document,
            result,
        },
    );
    let asked = Model::update(&mut state, Intent::Close);
    assert_eq!(sent(&asked), ["close"]);
    let closed = action(&mut state, &mut library, ScriptEditorAction::Close);
    assert_eq!(
        closed,
        [Effect::Publish(saved), Effect::ActionResult(Ok(None))]
    );
    assert!(state.editor().document.is_none());
}

/// Every answer over unsaved edits, their source with an error or not.
#[test]
fn the_close_question_carries_out_each_answer() {
    for error in [None, Some("line 1: no")] {
        for (answer, open, saved) in [
            (CloseAnswer::Cancel, true, false),
            (CloseAnswer::CloseWithoutSaving, false, false),
            (CloseAnswer::Save, false, true),
        ] {
            let name = format!("{answer:?} {error:?}");
            let (mut state, mut library) = typed_and_checked("plot(open)", error);
            assert!(!state.asking() && state.question(ON_TWO).is_none());
            carry_out(&mut state, &mut library, Intent::Close);
            let asked = state.question(ON_TWO).expect("asked");
            assert_eq!(asked.title, "copy has edits that are not saved.");
            let kept = "It has 1 error.\nCharts keep the last version that worked.";
            let body = if error.is_some() {
                kept
            } else {
                "Saving updates 2 charts."
            };
            assert_eq!(asked.body, body);
            let buttons = ["Cancel", "Close without saving", "Save and close"];
            assert_eq!(asked.buttons, buttons);
            assert_eq!((asked.enter, asked.escape), (Some(2), 0));
            carry_out(&mut state, &mut library, Intent::Leave(answer));
            assert!(!state.asking(), "{name}");
            assert_eq!(state.editor().document.is_some(), open, "{name}");
            assert_eq!(library.saved.len(), usize::from(saved), "{name}");
            if open {
                assert_eq!(state.editor().text(), "plot(open)", "{name}");
            }
        }
    }
}

/// The question says what a save would do, the footer what the charts do: only
/// they tell whether the save reached them.
#[test]
fn a_broken_source_is_said_to_stop_or_stay_as_its_charts_do() {
    let stops = "It stops on its charts.";
    let keeps = "Charts keep the last version that worked.";
    let doubt = "A strategy stops on its charts. An indicator keeps the last version that worked.";
    for (was, text, charts, asked) in [
        (true, "strategy(", ON_TWO, stops),
        (false, "plot(", ON_TWO, keeps),
        (false, "strategy(", ON_TWO, doubt),
        (true, "plot(", ON_TWO, doubt),
        (
            false,
            "plot(",
            on(2, 1, 1),
            "Charts still running it keep the last version that worked.",
        ),
        (
            false,
            "plot(",
            on(2, 0, 2),
            "It stays stopped on its charts.",
        ),
    ] {
        let (mut state, _) = typed_and_checked(text, Some("line 1: no"));
        state.strategy = Some(was);
        assert_eq!(state.at_stake(charts), ["It has 1 error.", asked]);
    }
    // A strategy on file, checked clean as an indicator and broken before a save.
    let (mut state, mut library) = typed_and_checked("strategy(", None);
    action(&mut state, &mut library, ScriptEditorAction::Save);
    for (at, text, error) in [(2000, "plot(", None), (3000, "plot(;", Some("line 1: no"))] {
        typed(&mut state, &mut library, text);
        let (revision, document, _) = due(&mut state, at);
        complete(&mut state, revision, document, error);
    }
    assert_eq!(state.at_stake(ON_TWO), ["It has 1 error.", doubt]);

    let one = "The last version that worked stays on 1 chart. Stopped with an error on 1 chart.";
    for (charts, footer) in [
        (ON_TWO, keeps),
        (on(2, 1, 1), one),
        (on(2, 0, 2), "Stopped with an error on 2 charts."),
    ] {
        for strategy in [false, true] {
            let (mut state, mut library) = typed_and_checked("strategy(", Some("line 1: no"));
            state.strategy = Some(strategy);
            action(&mut state, &mut library, ScriptEditorAction::Save);
            let footer = format!("Saved with 1 error. {footer}");
            assert_eq!(state.footer(charts), footer);
        }
    }
}

/// A refused save joins the question: nothing closes, and Cancel keeps the text.
#[test]
fn a_refused_save_keeps_the_question_and_the_panel() {
    let (mut state, mut library) = typed_and_checked("plot(open)", None);
    library.fail = true;
    carry_out(&mut state, &mut library, Intent::Close);
    carry_out(&mut state, &mut library, Intent::Leave(CloseAnswer::Save));
    let asked = state.question(NOWHERE).expect("still asking");
    assert_eq!(asked.note.as_deref(), Some("Not saved: save refused"));
    assert_eq!(asked.body, "");
    carry_out(&mut state, &mut library, Intent::Leave(CloseAnswer::Cancel));
    assert_eq!(state.editor().text(), "plot(open)");
    // An answer to a question that is gone does nothing.
    let late = Model::update(&mut state, Intent::Leave(CloseAnswer::Save));
    assert_eq!(late, []);
}

/// What others do to the script under an open question: another version on
/// file moves the keyboard to Cancel; the same text on file, a save by a call
/// or a new source leaves nothing to ask. No answer is given for the trader.
#[test]
fn an_outside_or_agent_change_under_the_question_never_loses_the_text() {
    let on_file = |source: &str| Intent::OnFile {
        modified: SystemTime::UNIX_EPOCH,
        source: source.to_owned(),
    };
    let asking = || {
        let (mut state, mut library) = typed_and_checked("plot(open)", None);
        carry_out(&mut state, &mut library, Intent::Close);
        (state, library)
    };
    let (mut state, mut library) = asking();
    Model::update(&mut state, on_file("plot(high)"));
    let asked = state.question(NOWHERE).expect("still asking");
    assert_eq!(asked.enter, Some(0));
    let elsewhere = "Saved by something else meanwhile. Saving replaces that version.";
    assert_eq!(asked.body, elsewhere);
    assert_eq!(state.editor().text(), "plot(open)");
    carry_out(&mut state, &mut library, Intent::Leave(CloseAnswer::Cancel));
    let load = Some("Load that version");
    assert_eq!(state.notice().unwrap().1, load);

    let (mut state, _) = asking();
    Model::update(&mut state, on_file("plot(open)"));
    assert!(!state.asking() && state.editor().document.is_some());

    let (mut state, mut library) = asking();
    action(&mut state, &mut library, ScriptEditorAction::Save);
    assert!(!state.asking() && state.editor().document.is_some());
    assert_eq!(library.saved.last().unwrap().source, "plot(open)");

    let (mut state, mut library) = asking();
    edit(&mut state, &mut library);
    assert!(!state.asking(), "it asked about another text");
}

#[test]
fn the_footer_counts_the_charts_that_draw_it_and_those_that_kept_the_old_version() {
    let (mut state, mut library) = (State::default(), Library::default());
    open(&mut state, &mut library);
    assert_eq!(state.footer(NOWHERE), "Checking source…");
    let (revision, document, _) = due(&mut state, 0);
    complete(&mut state, revision, document, None);
    let stopped = "Saved. Running on 1 chart. Stopped with an error on 2 charts.";
    for (charts, footer) in [
        (NOWHERE, "Saved. On no chart."),
        (on(1, 0, 0), "Saved. Running on 1 chart."),
        (
            on(3, 1, 0),
            "Saved. Running on 2 charts. 1 chart kept the old version.",
        ),
        (on(3, 0, 2), stopped),
    ] {
        assert_eq!(state.footer(charts), footer);
    }
    state.strategy = Some(true);
    let shown = "Saved. Shown on the chart, not armed.";
    assert_eq!(state.footer(ON_TWO), shown);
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
    for (on_screen, asking, focus, over, covered, owns) in [
        (true, false, Some(true), false, false, true),
        (true, false, Some(false), true, false, false),
        (true, false, None, true, false, true),
        (true, false, None, true, true, false),
        (true, false, None, false, false, false),
        (false, false, Some(true), true, false, false),
        (true, true, None, false, false, true),
        (true, true, Some(false), false, true, true),
        (false, true, None, true, false, false),
    ] {
        let name = format!("{on_screen} {asking} {focus:?} {over} {covered}");
        assert_eq!(
            owns_keys(on_screen, asking, focus, over, covered),
            owns,
            "{name}"
        );
    }
}

/// An open or a copy the library refuses, or one over unsaved edits, leaves the
/// script that stays open as it was: a Run that waits for its check, its
/// question and the time its file was last seen.
#[test]
fn a_refused_open_or_copy_leaves_the_open_script_as_it_was() {
    let missing = || ScriptEditorAction::Open {
        id: "missing".into(),
    };
    let copy = || ScriptEditorAction::Copy {
        id: "copy".into(),
        new_id: "missing".into(),
    };
    for refused in [missing, copy] {
        let (mut state, mut library) = (State::default(), Library::default());
        open(&mut state, &mut library);
        let at = SystemTime::UNIX_EPOCH;
        let source = "plot(close)".to_owned();
        let seen = Intent::OnFile {
            modified: at,
            source,
        };
        Model::update(&mut state, seen);
        carry_out(&mut state, &mut library, Intent::Run);
        let refuse = |state: &mut State, library: &mut Library| {
            let answer = action(state, library, refused());
            let [Effect::ActionResult(Err(_))] = &answer[..] else {
                panic!("{answer:?}")
            };
        };
        refuse(&mut state, &mut library);
        let (revision, document, _) = due(&mut state, 0);
        complete(&mut state, revision, document, None);
        assert!(state.run_due());
        let looked = Model::update(&mut state, Intent::Look(Some(LOOK_EVERY_MS)));
        let [Effect::Look { seen, .. }] = &looked[..] else {
            panic!("{looked:?}")
        };
        assert_eq!(*seen, Some(at));

        assert_eq!(state.save_to_quit(), [], "nothing is unsaved");
        typed(&mut state, &mut library, "plot(high)");
        carry_out(&mut state, &mut library, Intent::Close);
        refuse(&mut state, &mut library);
        assert!(state.asking());
        assert_eq!(state.editor().text(), "plot(high)");
        assert_eq!(state.save_to_quit(), [by_hand(EditorOperation::Save)]);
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
    let kept = "Saved with 1 error. Charts keep the last version that worked.";
    assert_eq!(state.footer(ON_TWO), kept);
    assert_eq!(state.footer(Charts::default()), "Saved with 1 error.");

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
