use super::*;
#[test]
fn terminal_provider_responses_are_readable_and_hide_remote_text() {
    for (response, message) in [
        (json!({"choices":[]}), "no choices"),
        (
            json!({"choices":[{"finish_reason":"length","message":{"content":"private remote text"}}]}),
            "did not finish",
        ),
        (
            json!({"choices":[{"message":{"refusal":"private remote text"}}]}),
            "declined",
        ),
        (
            json!({"choices":[{"finish_reason":"stop","message":{"content":"private remote text"}}]}),
            "invalid strategy reply",
        ),
    ] {
        let error = parse(&serde_json::to_vec(&response).unwrap()).unwrap_err();
        assert!(error.message().contains(message));
        assert!(!error.message().contains("private"));
    }
    assert_eq!(
        parse(b"{").unwrap_err(),
        ModelError::protocol("Malformed provider response")
    );
}

#[test]
fn the_prompt_carries_the_contract_and_alarm_template_script_api_answers() {
    let request = Request {
        revision: 1,
        context: crate::strategy_describe::tests::context(),
        transcript: vec![],
        repair: None,
    };
    let body: Value = serde_json::from_str(&body("model", &request).unwrap()).unwrap();
    let system = body["messages"][0]["content"].as_str().unwrap();
    let (_, alarm) = TEMPLATES.iter().find(|(role, _)| *role == "alarm").unwrap();
    assert!(system.contains(CONTRACT) && system.contains(alarm));
}
