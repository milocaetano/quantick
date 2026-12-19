use super::{ExecBridge, Mt5Connector, relay_lines};
use quantick_sources::config::MetaTraderBrokerSettings;
use quantick_trading::BrokerConnector;

/// A bridge whose process ran and ended: the test binary listing itself.
fn ended_bridge() -> ExecBridge {
    let child = std::process::Command::new(std::env::current_exe().expect("test binary"))
        .arg("--list")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("the test binary starts");
    let mut bridge = ExecBridge { child };
    bridge.child.wait().expect("it ends");
    bridge
}

#[test]
fn a_bridge_that_exited_is_not_running() {
    assert!(!ended_bridge().running());
}

#[test]
fn revive_relaunches_only_an_ended_bridge_behind_a_listener() {
    let settings = MetaTraderBrokerSettings {
        exec_bridge_command: Vec::new(),
        ..MetaTraderBrokerSettings::default()
    };
    let mut never_listened = Mt5Connector::new(settings.clone());
    never_listened.bridge = Some(ended_bridge());
    never_listened.revive("WINZ26");
    assert!(
        never_listened.bridge.is_some(),
        "no venue was built, so nothing is relaunched"
    );

    let mut connector = Mt5Connector::new(settings);
    connector.listening = true;
    connector.bridge = Some(ended_bridge());
    connector.revive("WINZ26");
    // The ended one is let go and a launch attempted; an empty command
    // launches nothing, which is all a test without Python can see.
    assert!(connector.bridge.is_none());
}

/// Two connectors in one process each own their secret file: the second
/// neither replaces the first's nor takes it away when it goes.
#[test]
fn each_connector_keeps_its_own_secret_file() {
    let settings = MetaTraderBrokerSettings {
        exec_port: 0,
        exec_bridge_command: Vec::new(),
        ..MetaTraderBrokerSettings::default()
    };
    let mut first = Mt5Connector::new(settings.clone());
    assert!(
        first.connect("WINZ26").is_some(),
        "the first venue is built"
    );
    let path = first.auth.as_ref().expect("a secret").file.path();
    let secret = std::fs::read(path).expect("the first secret file");
    let mut second = Mt5Connector::new(settings);
    assert!(
        second.connect("WINZ26").is_some(),
        "the second venue is built"
    );
    drop(second);
    assert_eq!(
        std::fs::read(path).ok(),
        Some(secret),
        "the first connector's secret file is untouched"
    );
}

#[test]
fn an_empty_command_launches_nothing() {
    let settings = MetaTraderBrokerSettings {
        exec_bridge_command: Vec::new(),
        ..MetaTraderBrokerSettings::default()
    };
    let secret = std::path::Path::new("unused.secret");
    assert!(ExecBridge::launch(&settings, "WINZ26", secret).is_none());
}

#[test]
fn a_missing_script_launches_nothing() {
    let settings = MetaTraderBrokerSettings {
        exec_bridge_command: vec![
            "python".to_owned(),
            "no/such/quantick_bridge_exec.py".to_owned(),
        ],
        ..MetaTraderBrokerSettings::default()
    };
    let secret = std::path::Path::new("unused.secret");
    assert!(ExecBridge::launch(&settings, "WINZ26", secret).is_none());
}

/// Every line the bridge prints reaches the log once and verbatim, blank
/// ones aside; one too long to hold is named rather than kept, and the line
/// after it is read whole.
#[test]
fn every_line_the_bridge_prints_is_relayed() {
    let long = "x".repeat(quantick_feed_mt5::MAX_LINE_BYTES + 10);
    let answered = r#"{"event_code":"EXEC_REQUEST_ANSWERED","request":"sltp","retcode":10016}"#;
    let printed = format!(
        "{answered}\n\n  \r\n{long}\nTraceback (most recent call last):\r\nthe last line, unterminated"
    );
    let mut said = Vec::new();
    relay_lines(std::io::Cursor::new(printed.into_bytes()), |line| {
        said.push(line.to_owned());
    });
    assert_eq!(
        said,
        [
            answered.to_owned(),
            format!(
                "a line over {} bytes was skipped",
                quantick_feed_mt5::MAX_LINE_BYTES
            ),
            "Traceback (most recent call last):".to_owned(),
            "the last line, unterminated".to_owned(),
        ]
    );
}
