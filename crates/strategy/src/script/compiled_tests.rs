use super::*;

#[test]
fn the_title_s_first_word_names_the_side_in_any_case() {
    for (title, side) in [
        ("Bull flip", Some(Side::Buy)),
        ("BUY the dip", Some(Side::Buy)),
        ("long", Some(Side::Buy)),
        ("Bear flip", Some(Side::Sell)),
        ("sell rally", Some(Side::Sell)),
        ("  Short squeeze", Some(Side::Sell)),
        ("Bullish engulfing", None),
        ("Flip bull", None),
        ("", None),
    ] {
        assert_eq!(side_of_title(title), side, "{title:?}");
    }
}
