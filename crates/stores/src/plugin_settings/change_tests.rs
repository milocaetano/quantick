#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use std::cell::{Cell, RefCell};
use std::path::PathBuf;

use super::*;
use crate::plugin_settings::SETTINGS_FILE;
use crate::scratch::ScratchDir;

const CANARY: &str = "canary-4c1e-secret";

fn manifest() -> PluginManifest {
    toml::from_str(
        r#"
schema = 1
id = "some-plugin"
name = "Some"
short_name = "S"
chip = "S"
version = "1"
capabilities = ["market_data"]
command = ["program"]

[[settings]]
key = "server"
label = "Server"
kind = "text"
env = "SOME_SERVER"
secret_destination = true

[[settings]]
key = "password"
label = "Password"
kind = "secret"
env = "SOME_PASSWORD"

[[settings]]
key = "token"
label = "Token"
kind = "secret"
env = "SOME_TOKEN"

[[settings]]
key = "depth"
label = "Depth"
kind = "number"
env = "SOME_DEPTH"
min = 1
default = 10
"#,
    )
    .unwrap()
}

#[derive(Default)]
struct Vault {
    held: RefCell<BTreeMap<String, Vec<u8>>>,
    /// Writes and deletes still to succeed; `None`: all of them.
    works: Cell<Option<u32>>,
}

impl Vault {
    fn change(&self) -> Result<(), StoreError> {
        match self.works.get() {
            Some(0) => Err(StoreError::invalid("the store failed")),
            left => {
                self.works.set(left.map(|left| left - 1));
                Ok(())
            }
        }
    }
    fn values(&self) -> Vec<Vec<u8>> {
        self.held.borrow().values().cloned().collect()
    }
}

impl SecretVault for Vault {
    fn read(&self, name: &str) -> Result<Option<Secret>, StoreError> {
        Ok(self.held.borrow().get(name).cloned().map(Secret::new))
    }
    fn write(&self, name: &str, secret: &Secret) -> Result<(), StoreError> {
        self.change()?;
        let held = secret.expose().to_vec();
        self.held.borrow_mut().insert(name.to_owned(), held);
        Ok(())
    }
    fn delete(&self, name: &str) -> Result<(), StoreError> {
        self.change()?;
        self.held.borrow_mut().remove(name);
        Ok(())
    }
}

struct Home {
    _scratch: ScratchDir,
    data: PathBuf,
    install: PathBuf,
    vault: Vault,
}

fn home() -> Home {
    let scratch = ScratchDir::new("plugin-settings-change");
    Home {
        data: scratch.path().join("plugin-data").join("some-plugin"),
        install: scratch.path().join("plugins").join("some-plugin"),
        _scratch: scratch,
        vault: Vault::default(),
    }
}

impl Home {
    fn apply(&self, change: Change) -> Result<Applied, Failed> {
        let none = |_: &str| None;
        apply(
            &manifest(),
            &self.data,
            &self.install,
            &self.vault,
            &none,
            change,
        )
    }
    fn file(&self) -> String {
        std::fs::read_to_string(self.data.join(SETTINGS_FILE)).unwrap_or_default()
    }
}

fn change(values: &[(&str, Option<SettingValue>)], secrets: &[(&str, Option<&str>)]) -> Change {
    let secret = |held: Option<&str>| held.map(|held| Secret::new(held.into()));
    Change {
        values: (values.iter())
            .map(|(key, value)| ((*key).to_owned(), value.clone()))
            .collect(),
        secrets: (secrets.iter())
            .map(|(key, held)| ((*key).to_owned(), secret(*held)))
            .collect(),
    }
}

fn text(value: &str) -> Option<SettingValue> {
    Some(SettingValue::Text(value.to_owned()))
}

#[test]
fn several_changes_land_at_once_and_a_repeat_applies_the_secret_again() {
    let home = home();
    let both = || change(&[("server", text("one"))], &[("password", Some(CANARY))]);
    let applied = home.apply(both()).unwrap();
    assert_eq!(applied.changed, ["password", "server"]);
    assert_eq!(home.vault.values(), [CANARY.as_bytes()]);
    assert!(!home.file().contains(CANARY));
    assert_eq!(home.apply(both()).unwrap().changed, ["password"]);
    let values = change(&[("server", text("one"))], &[]);
    assert_eq!(home.apply(values).unwrap(), Applied::default());
    let cleared = home.apply(change(&[], &[("password", None)])).unwrap();
    assert_eq!(cleared.changed, ["password"]);
    assert!(home.vault.values().is_empty());
}

#[test]
fn a_change_the_plugin_does_not_take_changes_nothing_and_quotes_nothing() {
    let long = "x".repeat(MAX_SECRET_BYTES + 1);
    let refused = [
        ("unknown value", change(&[(CANARY, text("a"))], &[])),
        ("unknown secret", change(&[], &[(CANARY, Some(CANARY))])),
        ("wrong type", change(&[("depth", text(CANARY))], &[])),
        (
            "secret as value",
            change(&[("password", text(CANARY))], &[]),
        ),
        ("value as secret", change(&[], &[("server", Some(CANARY))])),
        ("too short", change(&[], &[("password", Some("abc"))])),
        ("too long", change(&[], &[("password", Some(&long))])),
        (
            "control character",
            change(&[], &[("password", Some("ab\ncd"))]),
        ),
    ];
    for (case, mut refused) in refused {
        let home = home();
        refused
            .secrets
            .insert("token".to_owned(), Some(Secret::new(CANARY.into())));
        refused.values.insert("server".to_owned(), text("one"));
        let why = home.apply(refused).unwrap_err().to_string();
        assert!(!why.contains(CANARY), "{case}: {why}");
        assert_eq!(home.file(), "", "{case}");
        assert!(home.vault.values().is_empty(), "{case}");
    }
}

#[test]
fn a_store_that_fails_says_what_stayed_saved() {
    let next = |server: &str| {
        change(
            &[
                ("server", text(server)),
                ("depth", Some(SettingValue::Number(9))),
            ],
            &[("password", Some(CANARY)), ("token", Some(CANARY))],
        )
    };
    let start = || {
        let home = home();
        home.apply(change(
            &[("server", text("one"))],
            &[("password", Some("old-password"))],
        ))
        .unwrap();
        home
    };
    // (case, destination, writes that work, what is said, password in use)
    let rows = [
        (
            "none stored",
            "one",
            0,
            "nothing in use was changed; no value was saved",
            "old-password",
        ),
        (
            "one stored",
            "one",
            1,
            "saved all the same: password; no value was saved",
            CANARY,
        ),
        (
            "elsewhere",
            "two",
            1,
            "nothing in use was changed; no value was saved",
            "old-password",
        ),
    ];
    for (case, server, works, said, in_use) in rows {
        let home = start();
        let file = home.file();
        home.vault.works.set(Some(works));
        let why = home.apply(next(server)).unwrap_err().to_string();
        assert!(why.ends_with(said), "{case}: {why}");
        assert!(!why.contains(CANARY), "{case}: {why}");
        assert_eq!(home.file(), file, "{case}");
        assert!(home.vault.values().contains(&in_use.into()), "{case}");
    }
    // A file that takes no write is found before any secret is stored.
    let home = start();
    let newer = "version = 99\n";
    std::fs::write(home.data.join(SETTINGS_FILE), newer).unwrap();
    home.apply(next("one")).unwrap_err();
    assert_eq!(home.file(), newer);
    assert_eq!(home.vault.values(), [b"old-password"]);
}

#[test]
fn a_secret_the_store_keeps_is_said_after_the_values_are_saved() {
    let home = home();
    home.apply(change(&[], &[("password", Some(CANARY))]))
        .unwrap();
    home.vault.works.set(Some(0));
    let clear = change(&[("server", text("one"))], &[("password", None)]);
    let why = home.apply(clear).unwrap_err();
    assert!(matches!(&why, Failed::Store { saved, .. } if saved == &["server"]));
    let why = why.to_string();
    assert!(why.contains("were not removed: password"), "{why}");
    assert!(home.file().contains("one"), "{why}");
}

#[test]
fn a_new_destination_says_which_secrets_to_enter_again() {
    let home = home();
    home.apply(change(
        &[("server", text("one"))],
        &[("password", Some(CANARY))],
    ))
    .unwrap();
    let moved = home.apply(change(&[("server", text("two"))], &[])).unwrap();
    assert_eq!(moved.reenter, ["password"]);
    assert_eq!(moved.changed, ["server"]);
    let back = home.apply(change(&[("server", text("one"))], &[])).unwrap();
    assert!(back.reenter.is_empty());
    let entered = change(&[("server", text("two"))], &[("password", Some(CANARY))]);
    assert!(home.apply(entered).unwrap().reenter.is_empty());
    // A clear along with the move takes both.
    let cleared = change(&[("server", text("one"))], &[("password", None)]);
    home.apply(cleared).unwrap();
    assert!(home.vault.values().is_empty());
}

#[test]
fn the_view_says_where_each_value_comes_from_and_of_a_secret_only_whether_it_is_set() {
    let home = home();
    let manifest = manifest();
    let inherited = |name: &str| match name {
        "SOME_TOKEN" => Some(CANARY.to_owned()),
        "SOME_SERVER" => Some("inherited.example".to_owned()),
        _ => None,
    };
    let look = || {
        view(
            &manifest,
            &home.data,
            &home.install,
            &home.vault,
            &inherited,
        )
    };
    let shown = || {
        let (settings, problems) = look();
        assert!(problems.is_empty(), "{problems:?}");
        let one = |one: Setting| (one.secret_set, one.source, one.value);
        settings.into_iter().map(one).collect::<Vec<_>>()
    };
    let ten = Some(SettingValue::Number(10));
    assert_eq!(
        shown(),
        [
            (None, Some(Source::Inherited), None),
            (Some(false), None, None),
            (Some(true), Some(Source::Inherited), None),
            (None, Some(Source::Default), ten),
        ]
    );
    let saved = change(
        &[
            ("server", text("one")),
            ("depth", Some(SettingValue::Number(3))),
        ],
        &[("password", Some(CANARY))],
    );
    let no_env = |_: &str| None;
    apply(
        &manifest,
        &home.data,
        &home.install,
        &home.vault,
        &no_env,
        saved,
    )
    .unwrap();
    let shown = shown();
    assert_eq!(shown[1], (Some(true), Some(Source::Saved), None));
    let three = Some(SettingValue::Number(3));
    assert_eq!(shown[3], (None, Some(Source::Saved), three));
    // Stored, but no start could carry it.
    for held in home.vault.held.borrow_mut().values_mut() {
        *held = vec![0xff; 8];
    }
    let (settings, _) = look();
    assert_eq!(settings[1].secret_set, Some(false));
}

#[test]
fn a_secret_saved_before_the_data_folder_exists_is_found_once_it_does() {
    let home = home();
    let mut fresh = home.data.clone();
    fresh.pop();
    fresh.pop();
    let data = fresh
        .join("new-home")
        .join("plugin-data")
        .join("some-plugin");
    let none = |_: &str| None;
    let declared = manifest();
    let secret = change(&[], &[("password", Some(CANARY))]);
    apply(&declared, &data, &home.install, &home.vault, &none, secret).unwrap();
    std::fs::create_dir_all(&data).unwrap();
    let (settings, _) = view(&declared, &data, &home.install, &home.vault, &none);
    assert_eq!(settings[1].secret_set, Some(true));
}
