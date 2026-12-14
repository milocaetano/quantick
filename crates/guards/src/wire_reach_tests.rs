//! The wire shapes stay low in the graph: production code in `control-wire`
//! names only the sibling crates the old `control-schema` could link, so a
//! wire DTO cannot quietly take on a chart, drawing, paper or sim type because
//! a dependency was added for one line. The handlers are out of reach by
//! construction: `control-wire` ranks below them.
//! The sole paper exception is the named scalar P&L mode, owned by its catalog.

/// `control-schema`'s sibling dependencies when it folded, by package suffix.
const WIRE_MAY_REACH: &[&str] = &[
    "control",
    "control_host",
    "engine",
    "indicators",
    "layers",
    "operability",
    "orderbook",
    "orderflow",
    "pine",
    "session",
    "stores",
    "trading",
];

fn shares_pnl_mode(path: &str, line: &str) -> bool {
    path == "crates/control-wire/src/pnl_display.rs"
        && line.trim() == "pub use quantick_paper::instruments::PnlPrimary as PnlDisplayMode;"
}

#[test]
fn sharing_the_pnl_mode_does_not_admit_other_paper_imports() {
    let path = "crates/control-wire/src/pnl_display.rs";
    for (path, line) in [
        (path, "pub use quantick_paper::instruments::*;"),
        (path, "pub use quantick_paper::account::PaperAccount;"),
        (
            path,
            "pub use quantick_paper::instruments::{PnlPrimary, InstrumentCatalog};",
        ),
        (
            path,
            "pub use quantick_paper::instruments::PnlPrimary as PnlDisplayMode; use quantick_paper::PaperAccount;",
        ),
        (
            "crates/control-wire/src/trade.rs",
            "pub use quantick_paper::instruments::PnlPrimary as PnlDisplayMode;",
        ),
    ] {
        assert!(!shares_pnl_mode(path, line), "{path}: {line}");
    }
}

/// Every `quantick_<name>` a line of code names, comments excluded.
fn crate_names(line: &str) -> Vec<String> {
    let code = line.split("//").next().unwrap_or(line);
    let mut names = Vec::new();
    let mut rest = code;
    while let Some(at) = rest.find("quantick_") {
        let preceded = rest[..at]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
        let tail = &rest[at + "quantick_".len()..];
        let end = tail
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(tail.len());
        if !preceded && tail[end..].starts_with("::") {
            names.push(tail[..end].to_owned());
        }
        rest = &tail[end..];
    }
    names
}

#[test]
fn a_crate_path_is_read_from_code_only() {
    assert_eq!(
        crate_names("use quantick_chart::Bar; // quantick_sim::Order"),
        vec!["chart"]
    );
    assert!(crate_names("const X: &str = \"my_quantick_x\";").is_empty());
}

#[test]
fn wire_names_only_the_crates_control_schema_could_link() {
    let root = crate::workspace_root();
    let prefix = "crates/control-wire/src/";
    let source = crate::size::measure(&root);
    let mut scanned = 0;
    for (path, _) in source
        .counts
        .iter()
        .filter(|(path, _)| path.starts_with(prefix))
    {
        scanned += 1;
        let contents = std::fs::read_to_string(root.join(path)).unwrap();
        for line in crate::size::production_source(&contents) {
            for name in crate_names(line) {
                assert!(
                    WIRE_MAY_REACH.contains(&name.as_str()) || shares_pnl_mode(path, line),
                    "{path} names quantick_{name}, which the wire shapes may not link: \
                     keep the type in its owner and mirror it as a wire DTO with a `From`"
                );
            }
        }
    }
    assert!(scanned > 50, "the wire tree was not found: {scanned} files");
}
