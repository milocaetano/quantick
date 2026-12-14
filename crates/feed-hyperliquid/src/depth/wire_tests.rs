use super::*;

#[test]
fn acknowledgement_with_extra_fields_is_accepted() {
    let text = r#"{"channel":"subscriptionResponse","data":{"method":"subscribe","subscription":{"type":"l2Book","coin":"BTC","nSigFigs":null}}}"#;
    assert_eq!(parse_book_message(text).unwrap(), BookMessage::Subscribed);
}
