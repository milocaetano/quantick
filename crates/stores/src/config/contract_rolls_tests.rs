use crate::StoreError;
use crate::config::AppConfig;

fn config(rolls: &str) -> Result<AppConfig, StoreError> {
    let config: AppConfig = toml::from_str(&format!(
        r#"
default_feed = "b3"
default_symbol = "AAAZ26"
[[feeds]]
id = "b3"
name = "B3"
provider = "metatrader"
symbols = ["AAAZ26", "AAAG27"]
{rolls}
"#
    ))
    .map_err(StoreError::parse)?;
    config.validate()?;
    Ok(config)
}

#[test]
fn the_next_contract_comes_from_the_config_and_only_from_it() {
    let config = config(r#"contract_rolls = { "AAAZ26" = "AAAG27" }"#).unwrap();
    let feed = &config.feeds[0];
    assert_eq!(feed.next_contract("AAAZ26"), Some("AAAG27"));
    assert_eq!(feed.next_contract("AAAG27"), None);
}

#[test]
fn a_feed_without_the_key_rolls_nothing() {
    let config = config("").unwrap();
    assert_eq!(config.feeds[0].next_contract("AAAZ26"), None);
}

#[test]
fn a_typo_in_a_roll_is_refused_when_the_config_loads() {
    let empty = config(r#"contract_rolls = { "AAAZ26" = " " }"#).unwrap_err();
    assert!(empty.to_string().contains("empty contract"), "{empty}");
    let itself = config(r#"contract_rolls = { "AAAZ26" = "AAAZ26" }"#).unwrap_err();
    assert!(itself.to_string().contains("to itself"), "{itself}");
    let unknown = config(r#"contract_rolls = { "AAAZ62" = "AAAG27" }"#).unwrap_err();
    assert!(unknown.to_string().contains("does not offer"), "{unknown}");
}
