/// A plugin links this crate alone, so it may name std and the decimal type and
/// nothing else of quantick.
#[test]
fn the_contract_names_nothing_else_of_quantick() {
    let source = [include_str!("lib.rs"), include_str!("top_bar.rs")].concat();
    let code: Vec<&str> = (source.lines().map(str::trim))
        .filter(|line| !line.starts_with("//"))
        .collect();
    let used: Vec<&&str> = code
        .iter()
        .filter(|line| line.starts_with("use ") || line.starts_with("pub use "))
        .collect();
    assert_eq!(used, [&"use rust_decimal::Decimal;"]);
    for name in [
        "crate::",
        "super::",
        "quantick_",
        "serde",
        "std::fs",
        "std::time",
    ] {
        let named = code.iter().any(|line| line.contains(name));
        assert!(!named, "the contract names {name}");
    }
}
