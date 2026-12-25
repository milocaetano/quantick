use super::*;

/// An unconfigured worker is unavailable, and says so on every call instead
/// of queueing work nobody will answer.
#[test]
fn the_default_worker_is_unavailable() {
    let mut worker = Worker::default();
    assert!(!worker.available());
    assert_eq!(
        worker.validate_input("text"),
        Err("Strategy description is unavailable")
    );
    assert!(worker.poll().is_none());
}

/// Disabled settings never resolve the credential's environment name: a
/// switched-off provider reads no secret.
#[test]
fn disabled_settings_read_no_credential() {
    let disabled: Settings =
        toml::from_str("enabled=false\nkey='fixture-credential'").expect("the settings parse");
    let worker = Worker::configured(disabled, |_| panic!("disabled settings resolved env"))
        .expect("disabled settings are not an error");
    assert!(!worker.available());
}
#[path = "strategy_describe_tests/focused_tests.rs"]
mod focused;
#[path = "strategy_describe_tests/http_tests.rs"]
mod http;
