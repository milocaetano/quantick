//! What a launch says about the plugins it could not use as written. Alone in
//! its process: the notice and the log are the process's own.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use quantick_stores::plugins::launch_notice;
use std::sync::Arc;

mod plugin_launch;

#[test]
fn a_plugin_problem_is_logged_and_told_and_costs_no_other_plugin() {
    let home = plugin_launch::home("plugin-notice", "");
    let plugins = home.join("plugins");
    let broken = plugins.join("broken-tape");
    std::fs::create_dir_all(&broken).unwrap();
    std::fs::write(broken.join("plugin.toml"), "schema = 1\nid = [\n").unwrap();
    let nameless = plugins.join("nameless-tape");
    std::fs::create_dir_all(&nameless).unwrap();
    std::fs::write(nameless.join("plugin.toml"), "schema = 1\nid = \"x\"\n").unwrap();
    let manifest = plugins.join("other-tape").join("plugin.toml");
    let text = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(&manifest, text.replace("[\"BBB*\"]", "[\"BBB\", \"*\"]")).unwrap();

    let log = home.join("launch.log");
    let subscriber = tracing_subscriber::fmt()
        .with_writer(Arc::new(std::fs::File::create(&log).unwrap()))
        .with_ansi(false)
        .finish();
    let config = tracing::subscriber::with_default(subscriber, || {
        // It also asserts that both sound plugins are installed.
        plugin_launch::launch(&home, "")
    });
    assert!(config.feed("other-tape").is_some());

    let notice = launch_notice().expect("the trader is told");
    let lines: Vec<&str> = notice.lines().collect();
    assert_eq!(lines.len(), 4, "one line a problem: {notice}");
    for (line, opening, reason) in [
        (lines[0], "broken-tape was not loaded: ", "at line "),
        (lines[1], "nameless-tape was not loaded: ", "`name`"),
        (lines[2], "other-tape: ", "family 'BBB'"),
        (lines[3], "other-tape: ", "family '*'"),
    ] {
        let said = line.strip_prefix("Plugin folder ").expect(line);
        assert!(said.starts_with(opening), "{line}");
        assert!(line.contains(reason), "{line}");
    }
    let logged = std::fs::read_to_string(&log).unwrap();
    assert_eq!(logged.matches("PLUGIN_PROBLEM").count(), 4, "{logged}");
    assert_eq!(logged.matches("plugin_skipped").count(), 2, "{logged}");
}
