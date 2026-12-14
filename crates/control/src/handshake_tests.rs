use super::*;

#[test]
fn negotiation_selects_highest_overlap() {
    let client = ProtocolVersionRange::new(1, 4).unwrap();
    let server = ProtocolVersionRange::new(3, 5).unwrap();
    assert_eq!(client.negotiate(server), Some(4));
    assert_eq!(
        client.negotiate(ProtocolVersionRange::new(5, 6).unwrap()),
        None
    );
}

#[test]
fn token_debug_is_redacted() {
    let token = BearerToken::from_bytes([9; CONTROL_TOKEN_BYTES]);
    assert_eq!(format!("{token:?}"), "BearerToken(<redacted>)");
}
