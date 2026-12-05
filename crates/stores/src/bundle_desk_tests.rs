use std::path::{Path, PathBuf};

use crate::bundle;
use crate::bundle_desk::{CockpitDesk, RELOAD_ORDER, ReloadStep, export, import};
use crate::home::CockpitStore;
use crate::scratch::ScratchDir;

fn no_path(_: &str) -> PathBuf {
    PathBuf::new()
}

fn any_text(_: &str) -> Result<(), String> {
    Ok(())
}

/// Two stores, enough for a bundle to carry and an import to install.
const STORES: &[CockpitStore] = &[
    CockpitStore {
        key: "ui_state",
        file: "ui-state.toml",
        path: no_path,
        validate: any_text,
        in_bundle: true,
        local_keys: &[],
    },
    CockpitStore {
        key: "chart_layers",
        file: "chart-layers.toml",
        path: no_path,
        validate: any_text,
        in_bundle: true,
        local_keys: &[],
    },
];

/// A desk that records every call the sequence makes, in order.
#[derive(Default)]
struct Recorder {
    steps: Vec<String>,
    caveat: String,
}

impl CockpitDesk for Recorder {
    fn save_workspace(&mut self, reason: &'static str) {
        self.steps.push(format!("save {reason}"));
    }
    fn flush_layouts(&mut self) {
        self.steps.push("flush layouts".to_owned());
    }
    fn flush_stores(&mut self) -> String {
        self.steps.push("flush stores".to_owned());
        self.caveat.clone()
    }
    fn reload(&mut self, step: ReloadStep, imported: &[&str]) {
        self.steps.push(format!("reload {step:?} {imported:?}"));
    }
    fn visit_recent(&mut self, _: &Path) {
        self.steps.push("visit".to_owned());
    }
    fn note(&mut self, message: String) {
        self.steps.push(format!("note {message}"));
    }
}

/// A scratch home holding both stores' files, and the resolver into it.
fn home(name: &str) -> ScratchDir {
    let home = ScratchDir::new(name);
    for store in STORES {
        std::fs::write(home.path().join(store.file), "value = 1\n").unwrap();
    }
    home
}

fn in_home(home: &Path) -> impl Fn(&CockpitStore) -> PathBuf + '_ {
    move |store| home.join(store.file)
}

#[test]
fn an_export_saves_flushes_writes_then_visits_and_saves_the_recent_list() {
    let home = home("desk-export");
    let file = home.path().join("cockpit.qws.toml");
    let mut desk = Recorder {
        caveat: " (bubbles left out)".to_owned(),
        ..Recorder::default()
    };
    export(&mut desk, &file, STORES, &in_home(home.path()));
    assert!(file.is_file(), "the bundle reached the disk");
    let note = bundle::exported_note(&file, 2, " (bubbles left out)");
    assert_eq!(
        desk.steps,
        [
            "save export",
            "flush layouts",
            "flush stores",
            "visit",
            "save export_recent",
            &format!("note {note}"),
        ],
        "the flush's caveat reaches the note"
    );
}

#[test]
fn a_failed_export_notes_why_and_never_visits() {
    let home = home("desk-export-failed");
    std::fs::write(home.path().join("ui-state.toml"), "not = = toml").unwrap();
    let file = home.path().join("cockpit.qws.toml");
    let mut desk = Recorder::default();
    export(&mut desk, &file, STORES, &in_home(home.path()));
    assert!(!file.exists(), "nothing was written");
    assert_eq!(
        desk.steps[..3],
        ["save export", "flush layouts", "flush stores"]
    );
    assert_eq!(
        desk.steps.len(),
        4,
        "no visit and no second save: {:?}",
        desk.steps
    );
    assert!(
        desk.steps[3].starts_with("note Workspace not exported — "),
        "{:?}",
        desk.steps[3]
    );
}

#[test]
fn a_refused_import_flushed_the_layouts_and_reloads_and_visits_nothing() {
    let home = home("desk-import-refused");
    let file = home.path().join("future.qws.toml");
    std::fs::write(&file, "version = 99\n").unwrap();
    let mut desk = Recorder::default();
    import(&mut desk, &file, STORES, &in_home(home.path()));
    assert_eq!(desk.steps.len(), 2, "{:?}", desk.steps);
    assert_eq!(desk.steps[0], "flush layouts");
    assert!(
        desk.steps[1].starts_with("note Workspace not opened — "),
        "{:?}",
        desk.steps[1]
    );
}

#[test]
fn an_import_reloads_in_order_then_visits_and_saves_the_recent_list() {
    let home = home("desk-import");
    let file = home.path().join("cockpit.qws.toml");
    export(
        &mut Recorder::default(),
        &file,
        STORES,
        &in_home(home.path()),
    );
    let mut desk = Recorder::default();
    import(&mut desk, &file, STORES, &in_home(home.path()));
    let imported = ["ui_state", "chart_layers"];
    let reloads = RELOAD_ORDER
        .iter()
        .map(|step| format!("reload {step:?} {imported:?}"));
    let expected: Vec<String> = std::iter::once("flush layouts".to_owned())
        .chain(reloads)
        .chain(["visit".to_owned(), "save import_recent".to_owned()])
        .chain([format!("note {}", bundle::imported_note(&file, 2))])
        .collect();
    assert_eq!(desk.steps, expected);
}

#[test]
fn the_tabs_reload_before_the_chart_layers_and_bubbles_and_the_layouts_last() {
    let at = |step| RELOAD_ORDER.iter().position(|s| *s == step).unwrap();
    assert!(at(ReloadStep::Tabs) < at(ReloadStep::ChartLayers));
    assert!(at(ReloadStep::ChartLayers) < at(ReloadStep::BubbleAssets));
    assert_eq!(RELOAD_ORDER.last(), Some(&ReloadStep::Layouts));
}
