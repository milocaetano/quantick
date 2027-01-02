use super::*;

fn manifest(capabilities: &str, bridged: bool, setting: &str) -> PluginManifest {
    let text = format!(
        "schema = 1\nid = \"demo\"\nname = \"Demo\"\nshort_name = \"DEMO\"\nchip = \"D\"\n\
         version = \"0.1.0\"\ncapabilities = {capabilities}\ncommand = [\"demo\"]\n\
         bridged = {bridged}\n{setting}"
    );
    toml::from_str(&text).unwrap()
}

#[test]
fn a_search_starts_only_a_market_data_plugin_that_asks_for_no_login() {
    let secret = "[[settings]]\nkey = \"k\"\nlabel = \"K\"\nkind = \"secret\"\nenv = \"K\"\n";
    let needed =
        "[[settings]]\nkey = \"u\"\nlabel = \"U\"\nkind = \"text\"\nenv = \"U\"\nrequired = true\n";
    let data = "[\"market_data\"]";
    for (row, manifest, expected) in [
        ("public data", manifest(data, false, ""), true),
        (
            "sends orders",
            manifest("[\"market_data\", \"execution\"]", false, ""),
            false,
        ),
        ("bridges a desktop program", manifest(data, true, ""), true),
        ("has a password", manifest(data, false, secret), false),
        ("bridged, logs in", manifest(data, true, secret), false),
        (
            "bridged, sends orders",
            manifest("[\"market_data\", \"execution\"]", true, ""),
            false,
        ),
        ("needs a user", manifest(data, false, needed), false),
        ("declares nothing", manifest("[]", false, ""), false),
    ] {
        assert_eq!(startable(&manifest), expected, "{row}");
    }
}

/// A plugin that says hello and answers `list_symbols` with one contract.
const LISTS_WING27: &str = r#"
import json, socket, sys
flags = dict(zip(sys.argv[1::2], sys.argv[2::2]))
with open(flags["--secret-file"]) as held:
    secret = held.read().strip()
link = socket.create_connection((flags["--host"], int(flags["--port"])))
said = link.makefile("rw", encoding="utf-8", newline="\n")

def say(**frame):
    said.write(json.dumps(frame) + "\n")
    said.flush()

say(type="hello", protocol=1, plugin_id="demo-bridged", version="0.1.0",
    secret=secret, data_mode="realtime", capabilities={})
for line in said:
    asked = json.loads(line)
    if asked["type"] == "shutdown":
        break
    if asked["type"] == "list_symbols":
        say(type="symbols_list", request_id=asked["request_id"],
            symbols=[{"symbol": "WING27"}])
"#;

/// With no tab open, and so no session of it running, the search starts a
/// bridged plugin and lists what it answers.
#[tokio::test]
async fn a_search_starts_a_bridged_plugin_and_lists_what_it_answers() {
    let folder = crate::scratch::ScratchDir::new("search-bridged");
    std::fs::write(folder.path().join("fake.py"), LISTS_WING27).unwrap();
    let mut fake = manifest("[\"market_data\"]", true, "");
    fake.id = "demo-bridged".to_owned();
    fake.command = vec!["python".to_owned(), "fake.py".to_owned()];
    let plugin = (fake, folder.path().to_path_buf());

    let (state, symbols) = ask(plugin, "WING27".to_owned(), Arc::default(), |_| true).await;

    assert_eq!(state, AskState::Answered);
    let listed: Vec<_> = symbols.iter().map(|one| one.symbol.as_str()).collect();
    assert_eq!(listed, ["WING27"]);
    let slot = hub_slot_for("demo-bridged");
    let hub = slot.lock().await.take().expect("the session is kept");
    hub.stop().await;
}
