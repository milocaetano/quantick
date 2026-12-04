use super::*;
use crate::config::EMBEDDED_DEFAULT;
use serde::Deserialize;

#[derive(Deserialize, Default, Debug, PartialEq)]
#[serde(default, deny_unknown_fields)]
struct Private {
    key: Option<String>,
}

fn split(
    text: &str,
    admit: impl FnOnce(Private) -> Result<Private, &'static str>,
) -> Result<(AppConfig, Private), ConfigError> {
    parse_with_private_section(
        text,
        &ConfigSource::Embedded,
        Path::new("no-such-dir/quantick-symbols.toml"),
        "private_section",
        admit,
    )
}

#[test]
fn the_private_section_reaches_only_its_owner() {
    let text = format!("{EMBEDDED_DEFAULT}\n[private_section]\nkey = 'fixture'\n");
    let (config, private) = split(&text, Ok).expect("document splits");
    assert_eq!(private.key.as_deref(), Some("fixture"));
    assert!(config.validate().is_ok());
    let (_, absent) = split(EMBEDDED_DEFAULT, Ok).expect("no section is its default");
    assert_eq!(absent, Private::default());
}

#[test]
fn each_failure_reads_as_before_the_split() {
    let embedded = "<built-in default>";
    let section = |body: &str| format!("{EMBEDDED_DEFAULT}\n[private_section]\n{body}\n");
    for (row, text, refusal, message) in [
        (
            "invalid TOML",
            "a = = 1".to_owned(),
            None,
            format!("invalid TOML in config {embedded}: invalid TOML at byte Some(4)"),
        ),
        (
            "unknown section field",
            section("keys = 'x'"),
            None,
            format!("config {embedded} is inconsistent: invalid private_section settings"),
        ),
        (
            "owner refusal",
            section("key = 'x'"),
            Some("Owner refused"),
            format!("config {embedded} is inconsistent: Owner refused"),
        ),
    ] {
        let error = split(&text, |private| refusal.map_or(Ok(private), Err))
            .err()
            .unwrap_or_else(|| panic!("{row} is refused"));
        assert_eq!(error.to_string(), message, "{row}");
    }
}

#[test]
fn the_owner_refusal_wins_over_an_invalid_shared_document() {
    let text = "default_feed = 'missing'\n[private_section]\n";
    let error = split(text, |_| Err("Owner refused")).unwrap_err();
    assert!(error.to_string().ends_with("Owner refused"), "{error}");
}
