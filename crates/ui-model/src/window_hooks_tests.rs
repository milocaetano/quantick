use super::*;

#[test]
fn a_requested_size_is_honoured_however_small_it_is() {
    assert_eq!(parse_window_size("1280x720"), Some([1280.0, 720.0]));
    assert_eq!(parse_window_size(" 1280 X 720 "), Some([1280.0, 720.0]));
    assert_eq!(
        parse_window_size("200x100"),
        Some([200.0, 100.0]),
        "the hook reaches a degenerate layout on purpose"
    );
    assert_eq!(
        parse_window_size("1x1"),
        Some([1.0, 1.0]),
        "there is no floor left to hit"
    );
}

#[test]
fn a_malformed_size_is_rejected_rather_than_guessed_at() {
    for raw in [
        "",
        "1280",
        "1280x",
        "x720",
        "wide x tall",
        "0x0",
        "-5x10",
        "NaNx100",
        "100xinf",
    ] {
        assert_eq!(parse_window_size(raw), None, "{raw:?}");
    }
}
