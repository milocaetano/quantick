//! The wire shapes stay low in the graph after `control-schema` folded into
//! `control-handlers`: production code under `wire/` names only the sibling
//! crates the old crate could link, so a wire DTO cannot quietly take on a
//! chart, drawing, paper or sim type because its host crate links one. Nor
//! may it reach a handler module, through `crate::` or a `super::` chain
//! that climbs out of `wire`: `control-schema` could not see the handlers.
//! The family manifest's macro is the one root path it may name: a token
//! table that declares the wire modules, never a handler type. The one
//! handler item it may name is a family's `BEHAVIOURS`, through a manifest
//! metavariable: UI rows of an operability type, which the behaviour matrix
//! joins from families that dock them beside their handlers.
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
    path == "crates/control-handlers/src/wire/pnl_display.rs"
        && line.trim() == "pub use quantick_paper::instruments::PnlPrimary as PnlDisplayMode;"
}

#[test]
fn sharing_the_pnl_mode_does_not_admit_other_paper_imports() {
    let path = "crates/control-handlers/src/wire/pnl_display.rs";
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
            "crates/control-handlers/src/wire/trade.rs",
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

/// Whether a line of code leaves the wire tree, given how many modules
/// below `wire` its file sits (`wire/a.rs` is 1, `wire.rs` is 0).
fn leaves_wire(line: &str, depth: usize) -> bool {
    let code = line.split("//").next().unwrap_or(line);
    let host = code.match_indices("crate::").any(|(at, _)| {
        let preceded = code[..at]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
        let path = &code[at + "crate::".len()..];
        !preceded
            && !path.starts_with("wire::")
            && !path.starts_with("control_families!")
            && !docked_rows(path)
    });
    let climb = code
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == ':'))
        .map(|path| {
            path.split("::")
                .take_while(|segment| *segment == "super")
                .count()
        })
        .max()
        .unwrap_or(0);
    host || climb > depth
}

/// Whether a path below `crate::` is a family's docked UI rows,
/// `$family::BEHAVIOURS`, as only a manifest consumer can spell it.
fn docked_rows(path: &str) -> bool {
    path.strip_prefix('$')
        .and_then(|path| path.split_once("::"))
        .is_some_and(|(family, item)| {
            !family.is_empty()
                && family
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_')
                && item.strip_prefix("BEHAVIOURS").is_some_and(|rest| {
                    !rest.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_' || c == ':')
                })
        })
}

#[test]
fn a_path_out_of_wire_is_caught() {
    assert!(leaves_wire("use crate::annotate::pane_side;", 1));
    assert!(leaves_wire("use super::super::tabs::Tab;", 1));
    assert!(!leaves_wire("use super::super::catalog;", 2));
    assert!(!leaves_wire("use crate::wire::layout::descriptor;", 1));
    assert!(!leaves_wire("&[$crate::wire::readback::Readback]", 1));
    assert!(!leaves_wire("pub(crate) use super::layout;", 1));
    assert!(!leaves_wire("crate::control_families!(schema_modules);", 0));
    assert!(leaves_wire("use crate::control_families_port::Port;", 0));
    assert!(!leaves_wire("crate::$family::BEHAVIOURS", 1));
    assert!(leaves_wire("crate::$family::BEHAVIOURS_PORT", 1));
    assert!(leaves_wire("crate::$family::BEHAVIOURS::Port", 1));
    assert!(leaves_wire("crate::$family::Handler", 1));
    assert!(leaves_wire("crate::drawing_object::BEHAVIOURS", 1));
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
    let prefix = "crates/control-handlers/src/wire/";
    let source = crate::size::measure(&root);
    let mut scanned = 0;
    for (path, _) in source.counts.iter().filter(|(path, _)| {
        path.starts_with(prefix) || path == "crates/control-handlers/src/wire.rs"
    }) {
        scanned += 1;
        let contents = std::fs::read_to_string(root.join(path)).unwrap();
        let depth = path.matches('/').count() - 3;
        for line in crate::size::production_source(&contents) {
            assert!(
                !leaves_wire(line, depth),
                "{path} reaches a handler module from the wire shapes: {line}"
            );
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
