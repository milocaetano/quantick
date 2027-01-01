use super::*;
use crate::scratch::ScratchDir;
use quantick_feed::replay_download::DownloadRequest;

const TOOL: &str = if cfg!(windows) { "tool.exe" } else { "tool" };

fn install(root: &Path, word: &str) {
    let folder = root.join("replay-rules");
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(folder.join(TOOL), "x").expect("program");
    let manifest = format!(
        "schema = 1\nid = \"replay-rules\"\nname = \"Rules\"\nshort_name = \"R\"\n\
         chip = \"R\"\nversion = \"1.0.0\"\ncapabilities = [\"market_data\"]\n\
         command = [\"tool\"]\n[replay]\ncommand = [\"tool\", \"{word}\"]\n"
    );
    std::fs::write(folder.join("plugin.toml"), manifest).expect("manifest");
}

/// The first argument of the command a request would start, or the refusal.
fn asked(root: &Path, provider: &str, hash: Option<&str>) -> Result<String, DownloadError> {
    let grant = PluginVenueSettings {
        binary_sha256: hash.map(str::to_owned),
        ..PluginVenueSettings::default()
    };
    let grants = BTreeMap::from([("replay-rules".to_owned(), grant)]);
    let request = DownloadRequest {
        symbol: "XYZ".to_owned(),
        day: None,
        context_sessions: 0,
        out_dir: root.to_path_buf(),
        answers: Vec::new(),
    };
    let commands = source(provider, Some(root), &grants, None)?.commands(&request)?;
    let first = commands[0].get_args().next().expect("an argument");
    Ok(first.to_string_lossy().into_owned())
}

/// A plugin turned off, updated or given another hash since the last request
/// answers as it stands now.
#[test]
fn a_request_asks_the_plugin_as_it_stands() {
    let scratch = ScratchDir::new("replay_source");
    let root = scratch.path();
    let switch = |id: &str, on| PluginRegistry::set_enabled(root, id, on).expect("switched");
    install(root, "first");
    switch("replay-rules", true);
    assert_eq!(asked(root, "replay-rules", None), Ok("first".to_owned()));

    install(root, "second");
    assert_eq!(asked(root, "replay-rules", None), Ok("second".to_owned()));
    let wrong = "0".repeat(64);
    let refused = asked(root, "replay-rules", Some(&wrong));
    assert!(matches!(refused, Err(DownloadError::Refused(_))), "hash");

    switch("replay-rules", false);
    switch("metatrader", false);
    for (provider, name) in [("replay-rules", "Rules"), ("metatrader", "MetaTrader 5")] {
        let refused = asked(root, provider, None);
        assert_eq!(refused, Err(DownloadError::TurnedOff(name.to_owned())));
    }
    assert_eq!(asked(root, "nobody", None), Err(DownloadError::NoCommand));
}
