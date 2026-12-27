use super::*;

const ENABLED: &str = "enabled=true\nprovider='openai-compatible'\nmodel='fixture'\n";

fn decide(section: &str) -> Result<Option<ProviderPlan>, &'static str> {
    let settings: Settings = toml::from_str(section).expect("section parses");
    plan(settings, |name| {
        (name == "TEST_KEY").then(|| "fixture-credential".into())
    })
}

#[test]
fn every_misconfiguration_is_refused_in_its_own_words() {
    let pick = "Select openai-compatible and specify a model in strategy_describe";
    let wrong_endpoint = "Use an HTTP(S) endpoint without embedded credentials or a fragment";
    let enabled = |extra: &str| format!("{ENABLED}{extra}");
    for (row, section, refusal) in [
        (
            "other provider",
            "enabled=true\nprovider='other'\nmodel='fixture'\nkey='k-fixture'".to_owned(),
            pick,
        ),
        (
            "blank model",
            "enabled=true\nprovider='openai-compatible'\nmodel='  '\nkey='k-fixture'".to_owned(),
            pick,
        ),
        (
            "key and key_env",
            enabled("key='k-fixture'\nkey_env='TEST_KEY'"),
            "Configure only one of key and key_env in strategy_describe",
        ),
        (
            "ftp scheme",
            enabled("key='k-fixture'\nendpoint='ftp://host/v1'"),
            wrong_endpoint,
        ),
        (
            "leading space",
            enabled("key='k-fixture'\nendpoint=' https://host/v1'"),
            wrong_endpoint,
        ),
        (
            "userinfo",
            enabled("key='k-fixture'\nendpoint='https://user:pass@host/v1'"),
            wrong_endpoint,
        ),
        (
            "userinfo behind extra slashes",
            enabled("key='k-fixture'\nendpoint='http:////user@host/v1'"),
            wrong_endpoint,
        ),
        (
            "backslash after the scheme",
            enabled(
                r"key='k-fixture'
endpoint='https:\\user@host/v1'",
            ),
            wrong_endpoint,
        ),
        (
            "fragment",
            enabled("key='k-fixture'\nendpoint='https://host/v1#part'"),
            wrong_endpoint,
        ),
        (
            "key in the model",
            enabled("key='fixture'"),
            "Input contains the provider credential",
        ),
    ] {
        assert_eq!(decide(&section).err(), Some(refusal), "{row}");
    }
}

#[test]
fn plain_http_is_accepted_only_for_this_computer() {
    let refusal = "Use HTTPS for the strategy_describe endpoint; plain HTTP is only for localhost, 127.0.0.1 or [::1]";
    for (endpoint, accepted) in [
        ("http://localhost/v1", true),
        ("HTTP://LocalHost:11434/v1", true),
        ("http://127.0.0.1:8080/v1", true),
        ("http://127.0.0.1", true),
        ("http://[::1]/v1", true),
        ("http://[::1]:8080/v1", true),
        ("https://api.example.com/v1", true),
        ("https://192.168.0.10:8443/v1", true),
        ("http://api.example.com/v1", false),
        ("http://192.168.0.10:8080/v1", false),
        ("http://localhost.example.com/v1", false),
        ("http://127.0.0.1.example.com/v1", false),
        ("http://example.com/localhost", false),
        ("http://example.com?localhost", false),
        ("http://localhost\\t.example.com/v1", false),
        ("http:///example.com/v1", false),
        ("http://[::2]:8080/v1", false),
    ] {
        let decided = decide(&format!(
            "{ENABLED}key='fixture-credential'\nendpoint=\"{endpoint}\""
        ));
        let expected = if accepted { None } else { Some(refusal) };
        assert_eq!(decided.err(), expected, "{endpoint}");
    }
}

#[test]
fn a_disabled_or_keyless_section_is_off_without_refusal() {
    let disabled: Settings = toml::from_str("enabled=false\nprovider='other'").unwrap();
    let off = plan(disabled, |_| {
        panic!("a disabled section resolved the environment")
    });
    assert!(matches!(off, Ok(None)));
    for (row, extra) in [
        ("no key", ""),
        ("blank key", "key='   '"),
        ("unset key_env", "key_env='MISSING'"),
    ] {
        assert!(
            matches!(decide(&format!("{ENABLED}{extra}")), Ok(None)),
            "{row}"
        );
    }
}

#[test]
fn a_configured_section_trims_the_key_and_defaults_the_endpoint() {
    for (row, extra, endpoint) in [
        ("inline key", "key=' fixture-credential '", DEFAULT_ENDPOINT),
        ("key_env", "key_env='TEST_KEY'", DEFAULT_ENDPOINT),
        (
            "uppercase scheme and an @ in the query",
            "key='fixture-credential'\nendpoint='HTTP://127.0.0.1:9/v1?u=a@b'",
            "HTTP://127.0.0.1:9/v1?u=a@b",
        ),
    ] {
        let plan = decide(&format!("{ENABLED}{extra}")).expect(row).expect(row);
        assert_eq!(
            (plan.model.as_str(), plan.endpoint.as_str()),
            ("fixture", endpoint),
            "{row}"
        );
        assert_eq!(
            plan.credential.bearer(),
            "Bearer fixture-credential",
            "{row}"
        );
    }
}

#[test]
fn an_unknown_field_is_refused_by_the_section_reader() {
    assert!(toml::from_str::<Settings>("enabled=true\nkeys='x'").is_err());
}
