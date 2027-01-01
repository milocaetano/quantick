//! Invented rows in the archive's two layouts; nothing here is venue data.

use std::io::Cursor;

use super::*;

const DAY: &str = "2025-01-01";
/// 2025-01-01 00:00:00 UTC.
const MIDNIGHT_MS: i64 = 1_735_689_600_000;

fn convert(csv: &str) -> Result<(String, Vec<(i64, i64)>), Failure> {
    let mut out = Vec::new();
    let day = Day::parse(DAY).expect("a day");
    let gaps = trades(&mut Cursor::new(csv), &mut out, day, |_| {})?;
    Ok((String::from_utf8(out).expect("utf-8"), gaps))
}

fn row(id: u64, stamp: i64, maker: &str) -> String {
    format!("{id},100.50000000,0.00200000,1,1,{stamp},{maker}\n")
}

#[test]
fn a_resting_buyer_means_the_seller_crossed_in_both_stamp_units() {
    let spot = row(7, MIDNIGHT_MS * 1_000 + 1_234_999, "True")
        + &row(8, MIDNIGHT_MS * 1_000 + 3_600_000_000, "False");
    let futures =
        "agg_trade_id,price,quantity,first_trade_id,last_trade_id,transact_time,is_buyer_maker\n"
            .to_owned()
            + &row(7, MIDNIGHT_MS + 1_234, "true")
            + &row(8, MIDNIGHT_MS + 3_600_000, "false");
    let expected = "2025-01-01,00:00:01.234,100.5,0.002,S,7\n\
                    2025-01-01,01:00:00.000,100.5,0.002,B,8\n";
    for (layout, csv) in [
        ("spot, microseconds", spot),
        ("futures, milliseconds", futures),
    ] {
        let (rows, gaps) = convert(&csv).expect(layout);
        assert_eq!((rows.as_str(), gaps), (expected, vec![]), "{layout}");
    }
}

#[test]
fn a_jump_in_the_ids_is_a_hole_between_the_trades_around_it() {
    let csv = row(1, MIDNIGHT_MS + 10, "true")
        + &row(2, MIDNIGHT_MS + 20, "true")
        + &row(5, MIDNIGHT_MS + 90, "true");
    let (rows, gaps) = convert(&csv).expect("converted");
    assert_eq!(gaps, [(MIDNIGHT_MS + 20, MIDNIGHT_MS + 90)]);
    assert_eq!(rows.lines().count(), 3, "the hole is not filled");
}

#[test]
fn a_file_that_is_not_the_whole_day_in_order_is_refused() {
    let first = row(2, MIDNIGHT_MS + 10, "true");
    let cases = [
        ("no trade", String::new()),
        ("a cut row", first.clone() + "3,100.5,0.0"),
        ("an id repeated", first.clone() + &first),
        (
            "time going back",
            first.clone() + &row(3, MIDNIGHT_MS + 9, "true"),
        ),
        ("another day", row(2, MIDNIGHT_MS - 1, "true")),
        ("no side", row(2, MIDNIGHT_MS + 10, "maybe")),
    ];
    for (case, csv) in cases {
        assert!(matches!(convert(&csv), Err(Failure::Broken(_))), "{case}");
    }
}

#[test]
fn a_day_is_counted_across_months_and_leap_years() {
    let day = Day::parse("2024-03-01").expect("a day");
    assert_eq!(day.before(1).text(), "2024-02-29");
    assert_eq!(day.before(61).text(), "2023-12-31");
    assert_eq!(Day::of_ms(MIDNIGHT_MS).text(), DAY);
    for not_a_day in ["2025-02-29", "2025-13-01", "2025-1-1", "yesterday"] {
        assert_eq!(Day::parse(not_a_day), None, "{not_a_day}");
    }
}
