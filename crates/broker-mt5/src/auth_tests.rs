use super::*;

#[test]
fn hex_is_lowercase_and_two_digits_a_byte() {
    let mut bytes = [0u8; BRIDGE_SECRET_BYTES];
    bytes[0] = 0x0a;
    bytes[1] = 0xf0;
    let hex = BridgeSecret::from_bytes(bytes).to_hex();
    assert_eq!(hex.len(), BRIDGE_SECRET_BYTES * 2);
    assert!(hex.starts_with("0af000"), "{hex}");
}

#[test]
fn only_the_exact_hex_matches() {
    let secret = BridgeSecret::from_bytes([0xab; BRIDGE_SECRET_BYTES]);
    let hex = secret.to_hex();
    assert!(secret.matches(hex.as_bytes()));
    assert!(!secret.matches(hex.to_uppercase().as_bytes()));
    assert!(!secret.matches(&hex.as_bytes()[1..]));
    assert!(!secret.matches(b""));
}

#[test]
fn debug_never_shows_the_secret() {
    let secret = BridgeSecret::from_bytes([7; BRIDGE_SECRET_BYTES]);
    assert!(!format!("{secret:?}").contains(&secret.to_hex()));
}

#[test]
fn two_draws_differ() {
    let first = BridgeSecret::generate().expect("random source");
    let second = BridgeSecret::generate().expect("random source");
    assert_ne!(first.to_hex(), second.to_hex());
}
