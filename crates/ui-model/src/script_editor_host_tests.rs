use super::*;
use crate::Model as _;
use crate::error::ModelError;
use crate::script_editor::{Model, State};
use quantick_chart::indicator_registry::TabSlot;
use quantick_chart::indicator_session::SlotId;
use quantick_chart_interaction::pane::PaneSide;
use quantick_stores::script_library::ScriptEntry;
use quantick_workspace::lifetime::WorkspaceId;
use std::sync::mpsc::sync_channel;
use std::time::SystemTime;

/// Pine validates without an engine; a `.js` document loads on the shell's.
struct NoEngine;
impl ScriptRuntime for NoEngine {
    fn load(
        &self,
        _: &str,
        _: quantick_indicators::script_runtime::ScriptLimits,
    ) -> Result<
        Box<dyn quantick_indicators::script_runtime::Script>,
        quantick_indicators::script_runtime::ScriptFault,
    > {
        unreachable!("a Pine document loads no JavaScript")
    }
}

#[derive(Default)]
struct Library {
    saves: usize,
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
                source: "plot(close)".into(),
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

/// A host with `edited.pine` open, its source replaced and unsaved.
fn edited() -> Host {
    let mut host = Host::default();
    let id = "edited.pine".to_owned();
    apply(&mut host, ScriptEditorAction::Open { id }).unwrap();
    let source = "plot(close * 2)".to_owned();
    apply(&mut host, ScriptEditorAction::ReplaceSource { source }).unwrap();
    host
}

#[test]
fn an_action_returns_its_result_and_a_dirty_save_is_observed() {
    let mut host = edited();
    assert!(host.calls.is_empty(), "opening and editing observe nothing");
    let saved = apply(&mut host, ScriptEditorAction::Save).unwrap();
    assert_eq!(saved.unwrap().source, "plot(close * 2)");
    assert_eq!(host.calls, ["observe edited.pine"]);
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
    assert_eq!(host.calls, ["observe edited.pine", "validate 2"]);
    let (sender, receiver) = sync_channel(1);
    let mut pending = Some((2, receiver));
    let document = host.state.editor().document.clone().unwrap();
    sender.send(validation(2, document, &NoEngine)).unwrap();
    let intent = completion(&mut pending).expect("a finished validation");
    assert!(
        pending.is_none(),
        "a completion clears the pending validation"
    );
    settle(&mut host, intent);
    assert_eq!(host.calls.last().unwrap(), "publish plot(close * 2)");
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
    let document = |source: &str| ScriptDocument {
        id: "v.pine".into(),
        title: "v".into(),
        source: source.into(),
        read_only: false,
    };
    let (revision, _, error, inputs) = validation(
        3,
        document("x = input.int(9, \"Length\")\nplot(close * x)"),
        &NoEngine,
    );
    assert_eq!((revision, error, inputs.len()), (3, None, 1));
    let (_, _, error, inputs) = validation(4, document("plot(unknown_value)"), &NoEngine);
    assert!(error.is_some() && inputs.is_empty());
}

#[test]
fn a_saved_file_is_seen_by_every_slot_watching_it() {
    let dir = crate::scratch::ScratchDir::new("observe-saved");
    std::fs::write(dir.join("watched.pine"), "plot(close)\n").unwrap();
    let library = ScriptLibrary::open(dir.path());
    let index = library.index_of("watched.pine").unwrap();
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
        id: "watched.pine".into(),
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
