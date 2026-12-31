#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use std::cell::RefCell;

use quantick_sources::plugin::SettingValue;
use quantick_stores::plugin_settings::{Change, apply};

use super::*;

quantick_test_support::scratch!();

#[derive(Default)]
struct Vault(RefCell<BTreeMap<String, Vec<u8>>>);

impl SecretVault for Vault {
    fn read(&self, name: &str) -> Result<Option<Secret>, StoreError> {
        Ok(self.0.borrow().get(name).cloned().map(Secret::new))
    }
    fn write(&self, name: &str, secret: &Secret) -> Result<(), StoreError> {
        let held = secret.expose().to_vec();
        self.0.borrow_mut().insert(name.to_owned(), held);
        Ok(())
    }
    fn delete(&self, name: &str) -> Result<(), StoreError> {
        self.0.borrow_mut().remove(name);
        Ok(())
    }
}

fn manifest(capability: &str) -> PluginManifest {
    toml::from_str(&format!(
        "schema = 1\nid = \"some-{capability}\"\nname = \"N\"\nshort_name = \"N\"\n\
         chip = \"N\"\nversion = \"1\"\ncapabilities = [\"{capability}\"]\n\
         command = [\"program\"]\n\
         [[settings]]\nkey = \"server\"\nlabel = \"Server\"\nkind = \"text\"\n\
         env = \"N_SERVER\"\nsecret_destination = true\n\
         [[settings]]\nkey = \"word\"\nlabel = \"Word\"\nkind = \"secret\"\nenv = \"N_WORD\"\n"
    ))
    .unwrap()
}

#[test]
fn an_order_plugin_keeps_what_its_first_start_was_handed() {
    let scratch = ScratchDir::new("plugin-first-starts");
    let install = scratch.path().join("plugin");
    let first = FirstStarts::default();
    let vault = Vault::default();
    let start = |manifest: &PluginManifest| {
        let data = scratch.path().join("plugin-data").join(&manifest.id);
        let handed = first.handed(manifest, || read(manifest, &data, &install, &vault));
        let secret = |(_, held): &(String, Secret)| held.expose().to_vec();
        (
            handed.env.clone(),
            handed.secrets.iter().map(secret).collect::<Vec<_>>(),
        )
    };
    let save = |manifest: &PluginManifest, server: &str, word: &str| {
        let data = scratch.path().join("plugin-data").join(&manifest.id);
        let mut change = Change::default();
        let server = Some(SettingValue::Text(server.to_owned()));
        change.values.insert("server".to_owned(), server);
        let word = Some(Secret::new(word.into()));
        change.secrets.insert("word".to_owned(), word);
        apply(manifest, &data, &install, &vault, &|_| None, change).unwrap();
    };
    let handed = |server: &str, word: &str| {
        let env = vec![("N_SERVER".to_owned(), server.to_owned())];
        (env, vec![word.as_bytes().to_vec()])
    };
    for (capability, then) in [
        ("execution", handed("one", "first-word")),
        ("market_data", handed("two", "other-word")),
    ] {
        let manifest = manifest(capability);
        save(&manifest, "one", "first-word");
        assert_eq!(start(&manifest), handed("one", "first-word"));
        save(&manifest, "two", "other-word");
        assert_eq!(start(&manifest), then, "{capability}");
    }
}
