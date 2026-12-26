use super::*;
use crate::Model as _;
use crate::error::ModelError;
use crate::script_editor::{LOOK_EVERY_MS, Model, State};
use quantick_chart::indicator_registry::TabSlot;
use quantick_chart::indicator_session::SlotId;
use quantick_chart_interaction::pane::PaneSide;
use quantick_indicators::javascript::fake::{FAKE_RUNTIME, STEADY, closes};
use quantick_stores::script_library::ScriptEntry;
use quantick_workspace::lifetime::WorkspaceId;
use std::sync::mpsc::sync_channel;
use std::time::SystemTime;

#[derive(Default)]
struct Library {
    saves: usize,
    /// Set, what something else saved in every file, and when.
    outside: Option<(SystemTime, String)>,
    refuse_save: bool,
}
impl ScriptLibraryPort for Library {
    fn list(&self) -> &[ScriptEntry] {
        &[]
    }
    fn read(&self, id: &str) -> Result<ScriptDocument, quantick_stores::StoreError> {
        match id {
            "missing" => Err(quantick_stores::StoreError::invalid("no such script")),
            _ => Ok(ScriptDocument {
                id: id.into(),
                title: id.into(),
                source: (self.outside.as_ref())
                    .map_or_else(|| "plot(close)".into(), |(_, source)| source.clone()),
                read_only: false,
            }),
        }
    }
    fn copy(&mut self, _: &str, id: &str) -> Result<ScriptDocument, quantick_stores::StoreError> {
        self.read(id)
    }
    fn save(&mut self, _: &ScriptDocument) -> Result<(), quantick_stores::StoreError> {
        if self.refuse_save {
            return Err(quantick_stores::StoreError::invalid("save refused"));
        }
        self.saves += 1;
        Ok(())
    }
    fn modified(&self, _: &str) -> Option<SystemTime> {
        self.outside.as_ref().map(|(at, _)| *at)
    }
}

/// A host recording what the effects asked of it.
#[derive(Default)]
struct Host {
    state: State,
    library: Library,
    refuse_validation: bool,
    calls: Vec<String>,
}
impl EditorHost for Host {
    fn update(&mut self, intent: Intent) -> Vec<Effect> {
        Model::update(&mut self.state, intent)
    }
    fn library(&mut self) -> &mut dyn ScriptLibraryPort {
        &mut self.library
    }
    fn observe_saved(&mut self, document: &ScriptDocument) {
        self.calls.push(format!("observe {}", document.id));
    }
    fn publish(&mut self, document: &ScriptDocument) {
        self.calls.push(format!("publish {}", document.source));
    }
    fn validate(&mut self, revision: u64, _: ScriptDocument) -> Result<(), ModelError> {
        if self.refuse_validation {
            return Err("cannot validate source: no thread".into());
        }
        self.calls.push(format!("validate {revision}"));
        Ok(())
    }
}

/// A host with `edited.js` open, its source replaced and unsaved.
fn edited() -> Host {
    let mut host = Host::default();
    let id = "edited.js".to_owned();
    apply(&mut host, ScriptEditorAction::Open { id }).unwrap();
    let source = closes("Edited", 2);
    apply(&mut host, ScriptEditorAction::ReplaceSource { source }).unwrap();
    host
}

#[test]
fn an_action_returns_its_result_and_a_dirty_save_is_observed() {
    let mut host = edited();
    assert!(host.calls.is_empty(), "opening and editing observe nothing");
    let saved = apply(&mut host, ScriptEditorAction::Save).unwrap();
    assert_eq!(saved.unwrap().source, closes("Edited", 2));
    assert_eq!(host.calls, ["observe edited.js"]);
    assert_eq!(host.library.saves, 1);
    let id = "missing".to_owned();
    assert!(apply(&mut host, ScriptEditorAction::Open { id }).is_err());
    assert_eq!(host.calls.len(), 1, "a refusal observes nothing");
}

#[test]
fn an_idle_save_validates_and_its_completion_publishes() {
    let mut host = edited();
    settle(&mut host, Intent::Tick(0));
    settle(&mut host, Intent::Tick(350));
    assert_eq!(host.library.saves, 1);
    assert_eq!(host.calls, ["observe edited.js", "validate 2"]);
    let (sender, receiver) = sync_channel(1);
    let mut pending = Some((2, receiver));
    let document = host.state.editor().document.clone().unwrap();
    sender.send(validation(2, document, &FAKE_RUNTIME)).unwrap();
    let intent = completion(&mut pending).expect("a finished validation");
    assert!(
        pending.is_none(),
        "a completion clears the pending validation"
    );
    settle(&mut host, intent);
    assert_eq!(
        *host.calls.last().unwrap(),
        format!("publish {}", closes("Edited", 2))
    );
}

/// An outside save is seen within a second of the last look: the panel follows
/// it when clean, and asks when there are edits, whose text stays.
#[test]
fn the_editor_follows_an_outside_save_and_asks_over_unsaved_edits() {
    let saved = |host: &mut Host, seconds, source: &str| {
        let at = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(seconds);
        host.library.outside = Some((at, source.to_owned()));
    };
    let source = |host: &Host| host.state.editor().document.clone().unwrap().source;
    let mut host = Host::default();
    let id = "open.js".to_owned();
    apply(&mut host, ScriptEditorAction::Open { id }).unwrap();
    saved(&mut host, 1, "plot(open)");
    settle(&mut host, Intent::Look(Some(LOOK_EVERY_MS - 1)));
    assert_eq!(source(&host), "plot(close)", "not looked at yet");
    settle(&mut host, Intent::Look(Some(LOOK_EVERY_MS)));
    assert_eq!(source(&host), "plot(open)");
    assert!(host.state.notice().is_none() && host.state.editor().validation_pending());

    let typed = |source: &str| ScriptEditorAction::Type {
        source: source.to_owned(),
    };
    apply(&mut host, typed("plot(low)")).unwrap();
    saved(&mut host, 2, "plot(high)");
    settle(&mut host, Intent::Look(None));
    assert_eq!(source(&host), "plot(low)");
    let (_, load) = host.state.notice().expect("the panel asks");
    assert_eq!(load, Some("Load the saved version"));

    let checked = Intent::Failed {
        revision: host.state.editor().revision,
        error: "a check that ended".into(),
    };
    settle(&mut host, checked);
    // The panel's own Run lands, with one more letter typed since.
    let ran = "plot(low)".to_owned();
    settle_nothing(host.update(Intent::Run { source: ran }));
    apply(&mut host, typed("plot(low) ")).unwrap();
    saved(&mut host, 3, "plot(low)");
    settle(&mut host, Intent::Look(None));
    let (_, answer) = host.state.notice().expect("one letter is not saved");
    assert_eq!(answer, Some("Discard edits"));
}

fn settle_nothing(effects: Vec<Effect>) {
    assert!(matches!(effects.as_slice(), [Effect::Hand(_)]));
}

#[test]
fn a_refused_save_or_validation_start_fails_without_publishing() {
    for (refuse_save, diagnostic) in [
        (true, "save refused"),
        (false, "cannot validate source: no thread"),
    ] {
        let mut host = edited();
        host.library.refuse_save = refuse_save;
        host.refuse_validation = true;
        settle(&mut host, Intent::Tick(0));
        settle(&mut host, Intent::Tick(350));
        let editor = host.state.editor();
        let shown = editor.diagnostics.as_deref();
        assert_eq!(shown, Some(diagnostic), "row {diagnostic}");
        let typed = closes("Edited", 2);
        assert_eq!(editor.text(), typed, "row {diagnostic}: the draft stays");
        assert!(
            !host.calls.iter().any(|call| call.starts_with("publish")),
            "row {diagnostic}"
        );
    }
}

#[test]
fn a_pending_validation_waits_and_a_stopped_worker_fails_it() {
    let (sender, receiver) = sync_channel::<CompileResult>(1);
    let mut pending = Some((7, receiver));
    assert!(completion(&mut pending).is_none());
    assert!(pending.is_some(), "an unfinished validation stays pending");
    drop(sender);
    let Some(Intent::Failed { revision, error }) = completion(&mut pending) else {
        panic!("a stopped worker fails its revision")
    };
    assert_eq!(
        (revision, error.as_str()),
        (7, "source validation worker stopped")
    );
    assert!(pending.is_none());
    assert!(completion(&mut None).is_none());
}

#[test]
fn validation_reports_the_declared_inputs_or_the_error() {
    let document = |id: &str, source: String| ScriptDocument {
        id: id.into(),
        title: "v".into(),
        source,
        read_only: false,
    };
    let good = document("v.js", closes("V", 9));
    let checked = validation(3, good, &FAKE_RUNTIME);
    assert_eq!(
        (
            checked.revision,
            checked.error,
            checked.declared.inputs.len()
        ),
        (3, None, 1)
    );
    assert!(!checked.declared.strategy);
    let steady = document("v.js", STEADY.source.to_owned());
    assert!(validation(3, steady, &FAKE_RUNTIME).declared.strategy);
    let rows = [
        ("v.js", "plot(;".to_owned(), "JS_SYNTAX"),
        ("v.pine", closes("V", 9), "Pine is no longer supported"),
    ];
    for (id, source, expected) in rows {
        let CompileResult {
            error,
            declared,
            found,
            ..
        } = validation(4, document(id, source), &FAKE_RUNTIME);
        assert!(error.is_some_and(|error| error.contains(expected)), "{id}");
        assert_eq!(declared, Declared::default(), "{id}");
        assert_eq!(
            found.lint.is_empty(),
            id.ends_with(".pine"),
            "only a .js is linted"
        );
    }
}

#[test]
fn a_saved_file_is_seen_by_every_slot_watching_it() {
    let dir = crate::scratch::ScratchDir::new("observe-saved");
    std::fs::write(dir.join("watched.js"), "plot(close)\n").unwrap();
    let library = ScriptLibrary::open(dir.path());
    let index = library.index_of("watched.js").unwrap();
    let (_, modified) = library.file_info(index).unwrap();
    let mut registry = IndicatorRegistry::new(WorkspaceId(1));
    for slot in [1, 2] {
        let owner = TabSlot {
            workspace: WorkspaceId(1),
            pane: 1,
            tab: 1,
            side: PaneSide::Flow,
            slot: SlotId(slot),
        };
        registry.watch_script(owner, index, SystemTime::UNIX_EPOCH);
    }
    let document = library.read(index).unwrap().unwrap();
    let document = ScriptDocument {
        id: "watched.js".into(),
        title: "watched".into(),
        source: document,
        read_only: false,
    };
    observe_saved(&library, &mut registry, &document);
    let seen: Vec<_> = registry
        .script_files()
        .iter()
        .map(|(.., seen)| *seen)
        .collect();
    assert_eq!(seen, [modified, modified]);
}

#[test]
fn a_script_longer_than_the_lint_reads_is_not_linted() {
    let source = format!(
        "{}\n// {}",
        closes("V", 9),
        "x".repeat(quantick_script_lint::MAX_BYTES)
    );
    let long = ScriptDocument {
        id: "v.js".into(),
        title: "v".into(),
        source,
        read_only: false,
    };
    let checked = validation(5, long, &FAKE_RUNTIME);
    assert!(checked.found.lint.is_empty());
}
