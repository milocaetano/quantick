use super::*;

fn dec(text: &str) -> Decimal {
    text.parse().expect("a decimal")
}

const DAY: i64 = 20_000 * UTC_DAY_MS;

#[test]
fn a_day_starts_at_utc_midnight() {
    assert_eq!(utc_day_start(DAY), DAY);
    assert_eq!(utc_day_start(DAY + UTC_DAY_MS - 1), DAY);
    assert_eq!(utc_day_start(DAY + UTC_DAY_MS), DAY + UTC_DAY_MS);
    assert_eq!(utc_day_start(-1), -UTC_DAY_MS, "before 1970 floors too");
}

#[test]
fn a_daily_open_holds_for_its_utc_day_only() {
    let open = DayReference::daily_open(DAY, dec("76490"));
    assert_eq!(open.kind, DayReferenceKind::DailyOpen);
    assert!(!open.covers(DAY - 1));
    assert!(open.covers(DAY));
    assert!(open.covers(DAY + UTC_DAY_MS - 1));
    assert!(
        !open.covers(DAY + UTC_DAY_MS),
        "the next day needs its own open"
    );
}

#[test]
fn a_settlement_holds_only_for_the_span_the_venue_vouches_it_for() {
    let settled = DayReference::previous_settlement(dec("173170"), DAY, DAY + 10);
    assert_eq!(settled.kind, DayReferenceKind::PreviousSettlement);
    assert!(settled.covers(DAY) && settled.covers(DAY + 9));
    assert!(!settled.covers(DAY - 1), "a print before the reading");
    assert!(!settled.covers(DAY + 10), "the next session's print");
}

/// WIN on day N holds the N-1 settlement from its morning reading; B3
/// publishes day N's after the close, windowed for day N+1. The close
/// print keeps its change against the reference held for it.
#[test]
fn a_next_sessions_reference_leaves_the_held_one_covering_its_prints() {
    let (morning, close, next_day) = (DAY + 100, DAY + 900, DAY + UTC_DAY_MS);
    let mut quote = VenueQuote::default();
    quote.hold_day(Some(DayReference::previous_settlement(
        dec("171750"),
        morning,
        next_day,
    )));
    let tomorrow = next_day + UTC_DAY_MS;
    quote.hold_day(Some(DayReference::previous_settlement(
        dec("172000"),
        next_day,
        tomorrow,
    )));
    let held_at = |quote: &VenueQuote, at| quote.day_at(at).map(|day| day.price);
    assert_eq!(
        held_at(&quote, close),
        Some(dec("171750")),
        "the close print"
    );
    assert_eq!(held_at(&quote, next_day), Some(dec("172000")));
    assert_eq!(held_at(&quote, morning - 1), None, "before the reading");
    assert_eq!(held_at(&quote, tomorrow), None, "the day after waits");

    quote.hold_day(Some(DayReference::previous_settlement(
        dec("172005"),
        next_day,
        tomorrow,
    )));
    assert_eq!(
        held_at(&quote, next_day),
        Some(dec("172005")),
        "a correction replaces"
    );
    assert_eq!(held_at(&quote, close), Some(dec("171750")));
    let after = tomorrow + UTC_DAY_MS;
    quote.hold_day(Some(DayReference::previous_settlement(
        dec("172300"),
        tomorrow,
        after,
    )));
    assert_eq!(held_at(&quote, close), None, "two held at most");
    assert_eq!(held_at(&quote, next_day), Some(dec("172005")));
    assert_eq!(held_at(&quote, tomorrow), Some(dec("172300")));
    quote.hold_day(None);
    assert_eq!(quote, VenueQuote::default(), "a withdrawal clears them all");
}

#[test]
fn a_quote_keeps_the_most_decimals_its_prints_have_shown() {
    let mut quote = VenueQuote::default();
    quote.observe_price(dec("76200.01000000"));
    assert_eq!(quote.tape_decimals, 2, "padding is no decimal");
    for price in ["76200.00000000", "76200.10000000", "76200"] {
        quote.observe_price(dec(price));
    }
    assert_eq!(quote.tape_decimals, 2, "never shrinks");
    quote.observe_price(dec("76200.125"));
    assert_eq!(quote.tape_decimals, 3);
}

#[test]
fn a_newer_and_different_venue_price_outdates_the_newest_print() {
    let print = Trade {
        agg_id: 1,
        timestamp_ms: DAY,
        price: dec("168120"),
        quantity: Decimal::ONE,
        side: quantick_engine::Side::Buy,
    };
    for (name, last, outdated) in [
        ("none stated", None, false),
        ("another price", Some(("169820", 5_000)), true),
        ("the same price", Some(("168120.0", 5_000)), false),
        ("too close to tell", Some(("169820", 4_999)), false),
        ("stated before the print", Some(("169820", -5_000)), false),
    ] {
        let mut quote = VenueQuote::default();
        if let Some((price, later_ms)) = last {
            quote.hold_last(dec(price), DAY + later_ms);
        }
        assert_eq!(quote.outdates(&print), outdated, "{name}");
        quote.observe_live(dec("168125"));
        assert!(!quote.outdates(&print), "{name}: a live print answers it");
    }
}

#[test]
fn the_change_is_last_against_the_reference_in_percent() {
    let open = DayReference::daily_open(DAY, dec("80000"));
    assert_eq!(
        open.change_percent(dec("80896"), DAY + 5),
        Some(dec("1.12"))
    );
    assert_eq!(
        open.change_percent(dec("79696"), DAY + 5),
        Some(dec("-0.38"))
    );
    assert_eq!(open.change_percent(dec("80000"), DAY + 5), Some(dec("0")));
    assert_eq!(open.change_percent(dec("80896"), DAY + UTC_DAY_MS), None);
    let zero = DayReference::previous_settlement(dec("0"), 0, DAY + 1);
    assert_eq!(
        zero.change_percent(dec("1"), DAY),
        None,
        "never divided by zero"
    );
}
