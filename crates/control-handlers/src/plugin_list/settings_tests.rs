#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use std::cell::RefCell;

use quantick_control::envelope::ActorContext;
use quantick_control_wire::local_invoke::ActionOrigin;
use serde_json::json;

use super::*;
use crate::local_invoke::{LocalCall, prepare};
use crate::plugin_list::{Folders, Shelf};
use crate::scratch::ScratchDir;
use crate::test_support::{FakeAccess, FakeWindow, run_call};

const CANARY: &str = "canary-77aa-secret";

#[derive(Default)]
struct Vault(
    RefCell<BTreeMap<String, Vec<u8>>>,
    /// Writes fail.
    std::cell::Cell<bool>,
    /// Deletes fail.
    std::cell::Cell<bool>,
);

impl SecretVault for Vault {
    fn read(&self, name: &str) -> Result<Option<Secret>, quantick_stores::StoreError> {
        Ok(self.0.borrow().get(name).cloned().map(Secret::new))
    }
    fn write(&self, name: &str, secret: &Secret) -> Result<(), quantick_stores::StoreError> {
        if self.1.get() {
            return Err(quantick_stores::StoreError::invalid("the store failed"));
        }
        let held = secret.expose().to_vec();
        self.0.borrow_mut().insert(name.to_owned(), held);
        Ok(())
    }
    fn delete(&self, name: &str) -> Result<(), quantick_stores::StoreError> {
        if self.2.get() {
            return Err(quantick_stores::StoreError::invalid("the store failed"));
        }
        self.0.borrow_mut().remove(name);
        Ok(())
    }
}

struct Window {
    shelf: Shelf,
    home: PathBuf,
    vault: Vault,
    tabs: usize,
    restarted: Vec<String>,
    launched: Option<(PluginManifest, PathBuf)>,
    form: FormSlot,
}

struct Shell<'a>(&'a mut Window);

impl PluginSettingsPort for Shell<'_> {
    fn data_dir(&self, plugin: &str, _: &Path) -> Option<PathBuf> {
        Some(self.0.home.join("plugin-data").join(plugin))
    }
    fn vault(&self) -> &dyn SecretVault {
        &self.0.vault
    }
    fn inherited(&self, _: &str) -> Option<String> {
        None
    }
    fn launched(&self, plugin: &str) -> Option<(PluginManifest, PathBuf)> {
        let launched = self.0.launched.clone();
        launched.filter(|(manifest, _)| manifest.id == plugin)
    }
    fn restart(&mut self, plugin: &str) -> usize {
        self.0.restarted.push(plugin.to_owned());
        self.0.tabs
    }
    fn form(&mut self) -> &mut FormSlot {
        &mut self.0.form
    }
    fn form_edited(&self) -> bool {
        false
    }
}

impl Lend<PluginFolders> for Window {
    fn lend(&mut self) -> &mut Shelf {
        &mut self.shelf
    }
}

impl Lend<PluginProcesses> for Window {
    fn lend(&mut self) -> Box<dyn PluginSettingsPort + '_> {
        Box::new(Shell(self))
    }
}

fn manifest(id: &str, capability: &str, last: &str) -> String {
    format!(
        "schema = 1\nid = \"{id}\"\nname = \"N\"\nshort_name = \"N\"\nchip = \"N\"\n\
         version = \"1\"\ncapabilities = [\"{capability}\"]\ncommand = [\"program\"]\n\
         [[settings]]\nkey = \"depth\"\nlabel = \"Depth\"\nkind = \"number\"\nenv = \"N_DEPTH\"\n\
         [[settings]]\nkey = \"word\"\nlabel = \"Word\"\nkind = \"{last}\"\nenv = \"N_WORD\"\n"
    )
}

/// A window over three installed plugins: one with a secret, one that sends
/// orders and one with neither.
fn window() -> (ScratchDir, Window) {
    let scratch = ScratchDir::new("plugin-settings-calls");
    let plugins = scratch.join("plugins");
    for (id, capability, last) in [
        ("guarded", "market_data", "secret"),
        ("orders", "execution", "text"),
        ("plain", "market_data", "text"),
    ] {
        std::fs::create_dir_all(plugins.join(id)).unwrap();
        let file = plugins.join(id).join("plugin.toml");
        std::fs::write(file, manifest(id, capability, last)).unwrap();
    }
    let mut found = Folders::read(None);
    found.plugins = PluginRegistry::discover(&plugins);
    assert_eq!(found.plugins.installed().len(), 3);
    let window = Window {
        shelf: Shelf {
            found: Some(found),
            asked: None,
        },
        home: scratch.join("home"),
        vault: Vault::default(),
        tabs: 2,
        restarted: Vec::new(),
        launched: None,
        form: FormSlot::default(),
    };
    (scratch, window)
}

fn set(
    window: &mut Window,
    access: &mut FakeAccess,
    actor: &ActorContext,
    input: &Value,
) -> Result<Value, ControlError> {
    run_call::<PluginSettingsSetInput, Window>(window, access, actor, input)
}

/// Every byte of every file under `dir`.
fn files(dir: &Path) -> String {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return std::fs::read_to_string(dir).unwrap_or_default();
    };
    entries.map(|entry| files(&entry.unwrap().path())).collect()
}

#[test]
fn a_secret_reaches_the_vault_and_no_answer_refusal_journal_or_file() {
    let (scratch, mut window) = window();
    let mut access = FakeAccess::default();
    let (trader, agent) = (FakeWindow::trader(), FakeWindow::assistant());
    let mut said = Vec::new();
    let good = json!({ "plugin": "guarded", "set": { "depth": 5 },
        "secrets": { "word": CANARY } });
    said.push(format!(
        "{:?}",
        set(&mut window, &mut access, &trader, &good)
    ));
    let held: Vec<_> = window.vault.0.borrow().values().cloned().collect();
    assert_eq!(held, [CANARY.as_bytes()]);
    let read = run_call::<PluginSettingsReadInput, Window>(
        &mut window,
        &mut access,
        &agent,
        &json!({ "plugin": "guarded" }),
    )
    .expect("reading is open");
    assert_eq!(read["settings"][1]["secret_set"], true);
    assert_eq!(read["settings"][1].get("value"), None);
    assert_eq!(read["by_hand_only"], true);
    assert_eq!(read["settings"][0]["source"], "saved");
    assert_eq!(read["settings"][0].get("value"), None, "not to an agent");
    let by_hand = run_call::<PluginSettingsReadInput, Window>(
        &mut window,
        &mut access,
        &trader,
        &json!({ "plugin": "guarded" }),
    )
    .expect("reading is open");
    assert_eq!(by_hand["settings"][0]["value"], 5);
    said.push(read.to_string());
    let refused = [
        json!({ "plugin": "guarded", "set": { "depth": CANARY } }),
        json!({ "plugin": "guarded", "set": { "word": CANARY } }),
        json!({ "plugin": "guarded", "secrets": { "word": "abc" }, "set": { "depth": 1 } }),
        json!({ "plugin": "guarded", "secrets": { CANARY: CANARY } }),
        json!({ "plugin": CANARY, "secrets": { "word": CANARY } }),
        json!({ "plugin": "guarded", "secrets": { "word": CANARY }, "clear_secrets": ["word"] }),
        // What the decoder alone would quote.
        json!({ "plugin": "guarded", "secrets": CANARY }),
        json!({ "plugin": "guarded", CANARY: CANARY }),
    ];
    for input in &refused {
        let why = set(&mut window, &mut access, &trader, input).unwrap_err();
        said.push(format!("{why:?}"));
    }
    let wrong = json!({ "plugin": "guarded", "set": { "depth": "deep" } });
    let why = set(&mut window, &mut access, &trader, &wrong).unwrap_err();
    assert_eq!(why.code.as_str(), codes::INVALID_REQUEST);
    let why = set(&mut window, &mut access, &agent, &good).unwrap_err();
    assert_eq!(why.code.as_str(), codes::PERMISSION_DENIED);
    said.push(format!("{why:?}"));
    // Through the registry, as a press or a client comes: the schema's own
    // refusals, and a hand call on a replaying tab, which records no trace.
    let mut registry: ActionRegistry<Window, FakeAccess> = ActionRegistry::default();
    register(&mut registry).expect("the two calls dock");
    let session = scratch.join("session.qtr");
    let mut sequence = 1;
    let schema_refused = json!({ "plugin": "guarded", "secrets": { "word": [CANARY] } });
    for input in [schema_refused, good.clone()] {
        let call = LocalCall {
            capability_id: SET_CAPABILITY_ID,
            capability_version: 1,
            input,
            origin: ActionOrigin::Human,
        };
        let prepared = prepare(
            &registry,
            &window,
            call,
            Some((session.clone(), 1)),
            &mut sequence,
            Some(|_, _| FakeWindow::trader()),
        );
        match prepared {
            Err(why) => said.push(format!("{why:?}")),
            Ok(prepared) => {
                let outcome = (prepared.action.handler)(
                    &mut window,
                    &mut access,
                    &prepared.actor,
                    &prepared.input,
                );
                said.push(format!("{outcome:?}"));
            }
        }
    }
    assert_eq!(said.len(), 13);
    said.extend(access.events.iter().map(|event| event.payload.to_string()));
    said.push(files(scratch.path()));
    for text in &said {
        assert!(!text.contains(CANARY), "{text}");
    }
    assert_eq!(access.events.len(), 2, "one row for each change made");
    assert_eq!(access.events[0].kind.as_str(), SET_EVENT_KIND);
}

#[test]
fn each_change_says_how_it_applies() {
    let (_scratch, mut window) = window();
    let mut access = FakeAccess::default();
    let (trader, agent) = (FakeWindow::trader(), FakeWindow::assistant());
    let mut run = |window: &mut Window, actor, input: Value| {
        let answer = set(window, &mut access, actor, &input).expect("it sets");
        (
            answer["applies"].as_str().unwrap().to_owned(),
            answer["tabs"].clone(),
        )
    };
    let change = |plugin: &str, depth: i64| json!({ "plugin": plugin, "set": { "depth": depth } });
    let done = run(&mut window, &agent, change("plain", 1));
    assert_eq!(done, ("reconnecting".to_owned(), json!(2)), "an agent may");
    let done = run(&mut window, &agent, change("plain", 1));
    assert_eq!(done, ("nothing_to_apply".to_owned(), json!(0)));
    window.tabs = 0;
    let done = run(
        &mut window,
        &trader,
        json!({ "plugin": "plain", "clear": ["depth"] }),
    );
    assert_eq!(done, ("next_start".to_owned(), json!(0)));
    let done = run(&mut window, &trader, change("orders", 1));
    assert_eq!(done, ("quantick_restart".to_owned(), json!(0)));
    assert_eq!(
        window.restarted,
        ["plain", "plain"],
        "never one that sends orders"
    );
    let why = set(&mut window, &mut access, &agent, &change("orders", 2)).unwrap_err();
    assert_eq!(why.code.as_str(), codes::PERMISSION_DENIED);
}

#[test]
fn a_half_saved_change_is_journaled_and_restarts_nothing_until_sent_again() {
    let (_scratch, mut window) = window();
    let mut access = FakeAccess::default();
    let trader = FakeWindow::trader();
    let secret = json!({ "plugin": "guarded", "secrets": { "word": CANARY } });
    set(&mut window, &mut access, &trader, &secret).unwrap();
    let file = window.home.join("plugin-data").join("guarded");
    let again =
        json!({ "plugin": "guarded", "set": { "depth": 2 }, "secrets": { "word": CANARY } });
    window.vault.1.set(true);
    let why = set(&mut window, &mut access, &trader, &again).unwrap_err();
    let code = why.context.details.unwrap();
    assert_eq!(code["code"], "plugin_settings_not_saved");
    assert!(!files(&file).contains("depth"));
    window.vault.1.set(false);
    let blocked = json!({ "plugin": "guarded", "set": { "depth": 2 }, "clear_secrets": ["word"] });
    window.vault.2.set(true);
    let why = set(&mut window, &mut access, &trader, &blocked).unwrap_err();
    assert!(why.message.starts_with("partly saved"), "{}", why.message);
    let code = why.context.details.unwrap();
    assert_eq!(code["code"], "plugin_settings_partly_saved");
    assert_eq!(access.events.len(), 2);
    assert_eq!(access.events[1].payload["changed"], json!(["depth"]));
    assert_eq!(window.restarted, ["guarded"], "not after a failure");
    window.vault.2.set(false);
    set(&mut window, &mut access, &trader, &blocked).unwrap();
    assert_eq!(window.restarted, ["guarded", "guarded"]);
}

#[test]
fn what_runs_since_launch_decides_who_may_set_it() {
    let (scratch, mut window) = window();
    let mut access = FakeAccess::default();
    let agent = FakeWindow::assistant();
    let running: PluginManifest = toml::from_str(&manifest("plain", "execution", "text")).unwrap();
    window.launched = Some((running, scratch.join("plugins").join("plain")));
    let change = json!({ "plugin": "plain", "set": { "depth": 1 } });
    let why = set(&mut window, &mut access, &agent, &change).unwrap_err();
    assert_eq!(why.code.as_str(), codes::PERMISSION_DENIED);
}

#[test]
fn the_form_call_opens_only_a_plugin_with_settings_and_says_whose_is_open() {
    let (_scratch, mut window) = window();
    let mut access = FakeAccess::default();
    let agent = FakeWindow::assistant();
    let mut ask = |input: Value| {
        run_call::<PluginSettingsFormInput, Window>(&mut window, &mut access, &agent, &input)
    };
    assert_eq!(ask(json!({})).unwrap()["open"], Value::Null);
    let opened = ask(json!({ "plugin": "guarded" })).unwrap();
    assert_eq!(opened["open"], "guarded");
    assert!(ask(json!({ "plugin": "absent" })).is_err());
    assert!(ask(json!({ "plugin": "guarded", "close": true })).is_err());
    assert_eq!(ask(json!({})).unwrap()["open"], "guarded");
    assert_eq!(ask(json!({ "close": true })).unwrap()["open"], Value::Null);
}
