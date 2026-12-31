use super::*;
use crate::PluginManifest;

fn manifest(settings: &str, capability: &str) -> Result<(), String> {
    let command = match capability {
        "scripts" => "",
        _ => "command = [\"program\"]",
    };
    let text = format!(
        "schema = 1\nid = \"some-plugin\"\nname = \"Some\"\nshort_name = \"S\"\nchip = \"S\"\n\
         version = \"1\"\ncapabilities = [\"{capability}\"]\n{command}\n{settings}"
    );
    let parsed: PluginManifest = toml::from_str(&text).map_err(|error| error.to_string())?;
    parsed.validate().map_err(|error| error.to_string())
}

fn entry(rest: &str) -> String {
    let env = match rest.contains("env = ") {
        true => "",
        false => "env = \"ONE\"\n",
    };
    format!("[[settings]]\nkey = \"one\"\nlabel = \"One\"\n{env}{rest}\n")
}

#[test]
fn a_manifest_is_refused_for_a_setting_that_cannot_be_offered() {
    let good = entry("kind = \"number\"\nmin = 1\nmax = 9\ndefault = 3\nunit = \"ms\"");
    assert_eq!(manifest(&good, "market_data"), Ok(()));
    let secret = entry("kind = \"secret\"\nenv = \"SOME_PASSWORD\"\nrequired = true");
    assert_eq!(manifest(&secret, "market_data"), Ok(()));
    let twice = format!("{good}{good}");
    let shared = format!(
        "{secret}[[settings]]\nkey = \"two\"\nlabel = \"T\"\nkind = \"text\"\nenv = \"SOME_PASSWORD\""
    );
    for (case, settings) in [
        (
            "no env",
            "[[settings]]\nkey = \"one\"\nlabel = \"x\"\nkind = \"text\"".to_owned(),
        ),
        (
            "secret with default",
            entry("kind = \"secret\"\ndefault = \"x\""),
        ),
        (
            "reserved env",
            entry("kind = \"text\"\nenv = \"QUANTICK_X\""),
        ),
        ("lower env", entry("kind = \"text\"\nenv = \"path\"")),
        ("choice without choices", entry("kind = \"choice\"")),
        (
            "choices on text",
            entry("kind = \"text\"\nchoices = [\"a\"]"),
        ),
        (
            "min above max",
            entry("kind = \"number\"\nmin = 2\nmax = 1"),
        ),
        (
            "default outside",
            entry("kind = \"number\"\nmax = 2\ndefault = 3"),
        ),
        (
            "default of another kind",
            entry("kind = \"switch\"\ndefault = 3"),
        ),
        ("bad time", entry("kind = \"time\"\ndefault = \"24:00\"")),
        (
            "comma in a list",
            entry("kind = \"list\"\ndefault = [\"a,b\"]"),
        ),
        (
            "bad key",
            "[[settings]]\nkey = \"A b\"\nlabel = \"x\"\nenv = \"B\"\nkind = \"text\"".to_owned(),
        ),
        ("key twice", twice),
        ("env twice", shared),
    ] {
        assert!(manifest(&settings, "market_data").is_err(), "{case}");
    }
    assert!(manifest(&good, "scripts").is_err(), "no process to hand to");
}

#[test]
fn a_value_is_taken_by_its_own_kind_alone() {
    let spec: SettingSpec =
        toml::from_str("key = \"k\"\nlabel = \"K\"\nenv = \"K\"\nkind = \"secret\"").unwrap();
    let refused = spec.check(&SettingValue::Text("canary".to_owned()));
    assert!(!refused.unwrap_err().to_string().contains("canary"));
    assert_eq!(
        SettingValue::List(vec!["a".to_owned(), "b".to_owned()]).as_env(),
        "a,b"
    );
}
