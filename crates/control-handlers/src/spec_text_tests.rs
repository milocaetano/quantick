#[test]
fn pieces_are_written_as_their_constants_read() {
    const ROWS: [(&str, &str); 5] = [
        (spec_text!(Text("plain")), "plain"),
        (spec_text!(Count(0), Text(" · "), Count(4096)), "0 · 4096"),
        (
            spec_text!(Decimal(0.1), Text(".."), Decimal(1000.0)),
            "0.1..1000",
        ),
        (spec_text!(Decimal(0.0), Text(" "), Decimal(2.25)), "0 2.25"),
        (
            spec_text!(Decimal(0.005), Text(" "), Decimal(7.0625)),
            "0.005 7.0625",
        ),
    ];
    for (written, expected) in ROWS {
        assert_eq!(written, expected);
    }
}
