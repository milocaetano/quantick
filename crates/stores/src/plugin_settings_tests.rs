#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use super::*;
use crate::scratch::ScratchDir;

const CANARY: &str = "canary-9f3a-secret";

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
key = "user"
label = "User"
kind = "text"
env = "SOME_USER"

[[settings]]
key = "password"
label = "Password"
kind = "secret"
env = "SOME_PASSWORD"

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

/// What the store holds under whatever name it is asked for.
struct Vault(Result<Option<&'static str>, &'static str>);

impl SecretVault for Vault {
    fn read(&self, name: &str) -> Result<Option<Secret>, StoreError> {
        assert!(name.ends_with("/some-plugin/password"), "{name}");
        let held = self.0.map_err(StoreError::invalid)?;
        Ok(held.map(|secret| Secret::new(secret.into())))
    }

    fn write(&self, _: &str, _: &Secret) -> Result<(), StoreError> {
        panic!("a start writes no secret")
    }
    fn delete(&self, _: &str) -> Result<(), StoreError> {
        panic!("a start removes no secret")
    }
}

fn set(key: &str, value: SettingValue) -> (String, Option<SettingValue>) {
    (key.to_owned(), Some(value))
}

fn files(dir: &Path) -> String {
    let entries = std::fs::read_dir(dir).unwrap();
    entries
        .map(|entry| std::fs::read_to_string(entry.unwrap().path()).unwrap())
        .collect()
}

#[test]
fn a_start_gets_what_was_saved_and_no_file_gets_a_secret() {
    let dir = ScratchDir::new("plugin-settings-start");
    let manifest = manifest();
    let none = |_: &str| None;
    let changes = [
        set("user", SettingValue::Text("trader".into())),
        set("depth", SettingValue::Number(20)),
    ];
    save(&manifest, &dir, changes.into()).unwrap();
    let vault = Vault(Ok(Some(CANARY)));
    let (child, problems) = child_settings(&manifest, &dir, &dir, &vault, &none);

    assert_eq!(problems, Vec::<String>::new());
    let set_env = [("SOME_USER", "trader"), ("SOME_DEPTH", "20")];
    assert_eq!(
        child.env,
        set_env.map(|(n, v)| (n.to_owned(), v.to_owned()))
    );
    let secrets: Vec<_> = child.secrets.iter().map(|(n, s)| (n, s.expose())).collect();
    assert_eq!(secrets, [(&"SOME_PASSWORD".to_owned(), CANARY.as_bytes())]);
    assert!(!files(&dir).contains(CANARY));
}

#[test]
fn nothing_saved_sets_nothing_and_an_inherited_secret_is_only_hidden() {
    let dir = ScratchDir::new("plugin-settings-empty");
    let inherited = |name: &str| (name == "SOME_PASSWORD").then(|| CANARY.to_owned());
    for (case, vault, problems) in [
        ("none stored", Vault(Ok(None)), 0),
        ("a NUL in it", Vault(Ok(Some("canary-\0"))), 1),
        ("no store", Vault(Err("no store here")), 1),
    ] {
        let (child, said) = child_settings(&manifest(), &dir, &dir, &vault, &inherited);
        assert!(child.env.is_empty() && child.secrets.is_empty(), "{case}");
        assert_eq!(child.inherited.len(), 1, "{case}");
        assert_eq!(said.len(), problems, "{case}");
        assert!(!said.concat().contains(CANARY), "{case}");
    }
}

#[test]
fn an_unusable_file_is_kept_and_said_and_nothing_is_lost() {
    for (text, moved) in [("not = [toml", true), ("version = 9\n", false)] {
        let dir = ScratchDir::new("plugin-settings-unusable");
        let path = dir.join(SETTINGS_FILE);
        std::fs::write(&path, text).unwrap();
        assert_eq!(saved(&manifest(), &dir).problems.len(), 1, "{text}");
        let change = set("user", SettingValue::Text("x".into()));
        let written = save(&manifest(), &dir, [change].into());
        // A newer quantick's file stays in place, so nothing is saved.
        assert_eq!(written.is_ok(), moved, "{text}");
        let kept = match moved {
            true => dir.join(format!("{SETTINGS_FILE}.unreadable-1")),
            false => path,
        };
        assert_eq!(std::fs::read_to_string(kept).unwrap(), text);
    }
}

#[test]
fn a_value_the_manifest_does_not_take_is_said_kept_and_not_sent() {
    let dir = ScratchDir::new("plugin-settings-gone");
    let text = "version = 1\n[values]\ngone = 1\npassword = \"old\"\ndepth = 0\n";
    std::fs::write(dir.join(SETTINGS_FILE), text).unwrap();
    let found = saved(&manifest(), &dir);
    assert!(found.values.is_empty());
    assert_eq!(found.problems.len(), 3);

    let change = set("user", SettingValue::Text("trader".into()));
    save(&manifest(), &dir, [change].into()).unwrap();
    assert!(files(&dir).contains("gone = 1"));
    let refused = set("password", SettingValue::Text(CANARY.into()));
    let error = save(&manifest(), &dir, [refused].into()).unwrap_err();
    assert!(!error.to_string().contains(CANARY));
    assert!(!files(&dir).contains(CANARY));
}

#[test]
fn an_empty_value_is_not_set() {
    let dir = ScratchDir::new("plugin-settings-blank");
    let text = "version = 1\n[values]\nuser = \"\"\n";
    std::fs::write(dir.join(SETTINGS_FILE), text).unwrap();
    assert_eq!(saved(&manifest(), &dir), Saved::default());
    let change = set("user", SettingValue::Text(String::new()));
    save(&manifest(), &dir, [change].into()).unwrap();
    assert!(!files(&dir).contains("user"));
}

#[test]
fn a_secret_name_follows_both_folders_and_the_destination() {
    let home = std::env::current_dir().unwrap().join("Some Home");
    let plugin = home.join("plugins").join("p");
    let name = secret_name(&home, &plugin, "p", "k", "");
    assert_eq!(secret_name(&home.join(""), &plugin, "p", "k", ""), name);
    for (case, other) in [
        ("data", secret_name(&home.join("b"), &plugin, "p", "k", "")),
        ("folder", secret_name(&home, &home.join("p"), "p", "k", "")),
        (
            "destination",
            secret_name(&home, &plugin, "p", "k", "hosts=b\0"),
        ),
    ] {
        assert_ne!(other, name, "{case}");
    }
    if cfg!(windows) {
        let shouted = home.to_string_lossy().to_uppercase().replace('\\', "/");
        assert_eq!(
            secret_name(Path::new(&shouted), &plugin, "p", "k", ""),
            name
        );
    }
}

#[test]
fn a_secret_entered_for_one_destination_is_not_handed_for_another() {
    let dir = ScratchDir::new("plugin-settings-destination");
    let mut manifest = manifest();
    manifest.settings[0].secret_destination = true;
    let none = |_: &str| None;
    let values = BTreeMap::from([("user".to_owned(), SettingValue::Text("a".into()))]);
    let entered_for = destination(&manifest, &values, &none);
    let home = dir.ancestors().nth(2).unwrap();
    let kept = secret_name(home, &dir, "some-plugin", "password", &entered_for);
    for (value, handed) in [("a", 1), ("b", 0)] {
        let change = set("user", SettingValue::Text(value.into()));
        save(&manifest, &dir, [change].into()).unwrap();
        let vault = Only(kept.clone());
        let (child, _) = child_settings(&manifest, &dir, &dir, &vault, &none);
        assert_eq!(child.secrets.len(), handed, "{value}");
    }
}

/// A store that holds the canary under one name.
struct Only(String);

impl SecretVault for Only {
    fn read(&self, name: &str) -> Result<Option<Secret>, StoreError> {
        Ok((name == self.0).then(|| Secret::new(CANARY.into())))
    }

    fn write(&self, _: &str, _: &Secret) -> Result<(), StoreError> {
        panic!("a start writes no secret")
    }
    fn delete(&self, _: &str) -> Result<(), StoreError> {
        panic!("a start removes no secret")
    }
}
