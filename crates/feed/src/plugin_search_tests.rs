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
        ("waits on a terminal", manifest(data, true, ""), false),
        ("has a password", manifest(data, false, secret), false),
        ("needs a user", manifest(data, false, needed), false),
        ("declares nothing", manifest("[]", false, ""), false),
    ] {
        assert_eq!(startable(&manifest), expected, "{row}");
    }
}
