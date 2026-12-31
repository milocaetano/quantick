use super::*;
use crate::lines;
use crate::scratch_dir::ScratchDir;

const CLEAN: &str = "[dependencies]\n\
    quantick-plugin-api = { path = \"../../crates/plugin-api\" }\n\
    rust_decimal = { workspace = true }\n";
const LINTS: &str = "\n[lints]\nworkspace = true\n";

/// A workspace with one plugin folder of this manifest and source.
fn plugin(manifest: &str, source: &str) -> ScratchDir {
    let root = ScratchDir::new("plugin-folder");
    let src = root.join("plugins/trade-notes/src");
    fs::create_dir_all(&src).expect("scratch dirs are creatable");
    fs::write(root.join("plugins/trade-notes/Cargo.toml"), manifest)
        .expect("the manifest is writable");
    fs::write(src.join("lib.rs"), source).expect("the source is writable");
    root
}

#[test]
fn a_built_in_plugin_links_the_contract_and_general_libraries_alone() {
    let edge = |line: &str| format!("{CLEAN}{line}\n{LINTS}");
    let rows = [
        (format!("{CLEAN}{LINTS}"), None),
        (
            edge("quantick-paper = { path = \"../../crates/paper\" }"),
            Some("depends on `quantick-paper`"),
        ),
        (
            edge("[dev-dependencies]\nquantick-sim = { path = \"../../crates/sim\" }"),
            Some("depends on `quantick-sim`"),
        ),
        (
            edge("notes = { path = \"../notes\" }"),
            Some("depends on `notes`"),
        ),
        (
            edge("serde = { version = \"1\", features = [\"workspace\"] }"),
            Some("`serde` states a version of its own"),
        ),
        (
            edge("tokio = { workspace = true }"),
            Some("depends on `tokio`, a toolkit or a runtime"),
        ),
        (
            edge("egui-phosphor = { workspace = true }"),
            Some("depends on `egui-phosphor`, a toolkit or a runtime"),
        ),
        (
            CLEAN.to_owned(),
            Some("does not inherit the workspace lints"),
        ),
        // A program apart answers to its own workspace.
        (format!("[workspace]\n{}", edge("tokio = \"1\"")), None),
    ];
    for (manifest, wanted) in rows {
        let found = check(plugin(&manifest, "").path());
        assert_eq!(
            lines(&found),
            wanted.map_or_else(String::new, |what| {
                format!("plugins/trade-notes/Cargo.toml: {what} — {RULE}")
            }),
            "{manifest}"
        );
    }
}

#[test]
fn a_built_in_plugin_is_scanned_like_a_headless_crate() {
    let manifest = format!("{CLEAN}{LINTS}");
    let root = plugin(&manifest, "fn a() { let b = std::time::Instant::now(); }\n");
    let found = lines(&crate::headless::check(root.path()));
    assert!(
        found.starts_with("plugins/trade-notes/src/lib.rs:1: reaches `Instant::now`"),
        "{found}"
    );
    let apart = plugin(
        &format!("[workspace]\n{manifest}"),
        "fn a() { let b = std::time::Instant::now(); }\n",
    );
    assert_eq!(lines(&crate::headless::check(apart.path())), "");
}

#[test]
fn only_the_crate_that_registers_plugins_may_link_one() {
    assert!(may_link("control-handlers", "../plugins/notes"));
    assert!(!may_link("ui-egui", "../plugins/notes"));
    assert!(!may_link("control-handlers", "../elsewhere/notes"));
    assert!(!may_link("control-handlers", "../plugins/group/notes"));
}

#[test]
fn a_new_compiled_in_plugin_is_sent_to_the_guide() {
    let root = plugin(&format!("{CLEAN}{LINTS}"), "");
    let folder = root.join("plugins/fresh");
    fs::create_dir_all(&folder).expect("scratch dirs are creatable");
    fs::write(folder.join("Cargo.toml"), format!("{CLEAN}{LINTS}")).expect("writable");
    assert_eq!(
        lines(&check(root.path())),
        format!("plugins/fresh/Cargo.toml: a new plugin compiled into quantick — {GUIDE}")
    );
}
