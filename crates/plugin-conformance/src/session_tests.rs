use super::*;

#[test]
fn a_last_price_must_be_an_exact_string() {
    for (last, accepted) in [
        ("\"168050\"", true),
        ("168050", false),
        ("\"1_000\"", false),
        ("\"0\"", false),
    ] {
        let line = format!(r#"{{"type":"quote_reference","symbol":"X","last":{last}}}"#);
        let read = read_message(&line);
        assert_eq!(read.is_ok(), accepted, "{line}: {read:?}");
    }
}
