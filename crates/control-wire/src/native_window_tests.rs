use super::*;
#[test]
fn pending_requests_are_bounded_and_explicit_retries_are_safe() {
    let mut requests = WindowRequests::default();
    requests.request(WindowState::Maximized).unwrap();
    requests.request(WindowState::Maximized).unwrap();
    assert!(requests.request(WindowState::Normal).is_err());
    assert_eq!(requests.take(), Some(WindowState::Maximized));
    assert_eq!(requests.take(), None);
    requests.request(WindowState::Normal).unwrap();
    assert_eq!(requests.take(), Some(WindowState::Normal));
}
#[test]
fn malformed_or_additional_window_fields_are_rejected() {
    for input in [
        serde_json::json!({"state":"toggle"}),
        serde_json::json!({"state":"maximized", "extra":true}),
    ] {
        assert!(serde_json::from_value::<WindowInput>(input).is_err());
    }
}
