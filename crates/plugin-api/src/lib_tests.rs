/// A plugin links this crate alone, so it may name std and the decimal type and
/// nothing else of quantick.
#[test]
fn the_contract_names_nothing_else_of_quantick() {
    let source = [
        include_str!("lib.rs"),
        include_str!("notices.rs"),
        include_str!("plugin.rs"),
        include_str!("settings.rs"),
        include_str!("top_bar.rs"),
    ]
    .concat();
    let code: Vec<&str> = (source.lines().map(str::trim))
        .filter(|line| !line.starts_with("//"))
        .collect();
    let used: Vec<&&str> = code
        .iter()
        .filter(|line| line.starts_with("use ") || line.starts_with("pub use "))
        .filter(|line| !line.starts_with("use crate::"))
        .collect();
    let outside = [
        "use rust_decimal::Decimal;",
        "use std::ops::RangeInclusive;",
    ];
    assert_eq!(used, outside.iter().collect::<Vec<_>>());
    for name in ["super::", "quantick_", "serde", "std::fs", "std::time"] {
        let named = code.iter().any(|line| line.contains(name));
        assert!(!named, "the contract names {name}");
    }
}

/// Throwaway: a plugin with one door only, and one with none.
#[test]
fn a_plugin_may_fill_any_one_door() {
    use crate::plugin::Plugin;
    use crate::settings::{Part, Row};
    const ROWS: &[Row] = &[Row {
        switch: "on",
        parts: &[Part::Words("Do it")],
        hint: "",
    }];
    let bare = Plugin::new("x", "X", "1");
    assert!(bare.doors().is_empty());
    assert_eq!(bare.calls(&["window.open"]).doors(), ["calls"]);
    assert_eq!(bare.settings(ROWS).doors(), ["settings"]);
    assert_eq!(bare.storage("x.toml").doors(), ["storage"]);
}
