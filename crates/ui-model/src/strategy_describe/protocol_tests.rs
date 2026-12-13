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
