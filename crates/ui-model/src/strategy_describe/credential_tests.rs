use super::*;
use crate::strategy_describe::Diagnostic;
use quantick_session::script_strategies::ScriptPlacement;
use std::sync::Arc;

#[test]
fn credential_echo_is_distinct_from_an_incidental_letter() {
    assert!(!includes_credential("exit on reversal", "x"));
    assert!(includes_credential("Bearer x.", "x"));
    assert!(includes_credential(
        "credential: (sk-test-only)",
        "sk-test-only"
    ));
}

#[test]
fn outbound_repair_and_chart_fields_are_checked_before_serialization() {
    let credential = Credential::new(r#"fixture-"quoted"-secret"#);
    let context = Context {
        workspace: quantick_workspace::lifetime::WorkspaceId(1),
        tab: 3,
        pane: 7,
        feed: "test".into(),
        symbol: "TEST".into(),
        bars: "renko:3".into(),
        placement: ScriptPlacement::Anywhere,
        indicators: vec![],
        drawings: vec![],
        availability: vec![],
        history: vec![],
    };
    let mut request = Request {
        revision: 1,
        context: Arc::new(context),
        transcript: vec![],
        repair: None,
    };
    assert!(credential.request(&request).is_ok());
    Arc::make_mut(&mut request.context)
        .indicators
        .push(credential.0.to_string());
    assert!(credential.request(&request).is_err());
    Arc::make_mut(&mut request.context).indicators.clear();
    request.repair = Some((
        "source".into(),
        vec![Diagnostic {
            line: Some(1),
            code: "JS_THROWN".into(),
            message: credential.0.to_string(),
        }],
    ));
    assert!(credential.request(&request).is_err());
}
