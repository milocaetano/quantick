use super::*;

#[test]
fn book_depth_defaults_and_clamps_the_environment_value() {
    assert_eq!(book_depth(None), DEFAULT_BOOK_DEPTH);
    assert_eq!(book_depth(Some("")), DEFAULT_BOOK_DEPTH);
    assert_eq!(book_depth(Some("invalid")), DEFAULT_BOOK_DEPTH);
    assert_eq!(book_depth(Some("0")), 1);
    assert_eq!(book_depth(Some("2500")), 2_500);
    assert_eq!(book_depth(Some("999999")), crate::depth::MAX_DEPTH_LIMIT);
}
