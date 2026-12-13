use super::*;

fn row(time_ms: i64, o: &str, h: &str, l: &str, c: &str, v: &str) -> RateRow {
    RateRow(
        time_ms,
        o.to_string(),
        h.to_string(),
        l.to_string(),
        c.to_string(),
        v.to_string(),
    )
}

fn dec(s: &str) -> Decimal {
    Decimal::from_str(s).unwrap()
}

#[test]
fn a_candle_maps_to_its_bucket_in_utc() {
    // B3 server time is UTC−3, so a bucket stamped 16:31:00 local is
    // 19:31:00 UTC. The bar covers the whole minute, ending one
    // millisecond before the next bucket starts.
    let mut mapper = RateMapper::new(60_000, -10_800);
    let bar = mapper
        .map(&row(
            1_784_824_260_000,
            "177790",
            "177850",
            "177780",
            "177800",
            "1234",
        ))
        .expect("a well-formed candle maps");

    assert_eq!(bar.open_time, 1_784_824_260_000 + 10_800_000);
    assert_eq!(bar.close_time, bar.open_time + 59_999);
    assert_eq!(bar.open, dec("177790"));
    assert_eq!(bar.high, dec("177850"));
    assert_eq!(bar.low, dec("177780"));
    assert_eq!(bar.close, dec("177800"));
    assert_eq!(mapper.stats.mapped, 1);
}

#[test]
fn a_daily_candle_covers_the_servers_whole_day() {
    // A D1 bar stamped 2024-02-05 00:00 on a B3 server (UTC-3) opened at
    // 03:00 UTC and covers the 24 hours from there: the server's day,
    // which the fold places in the UTC day holding most of it.
    let day_ms = 86_400_000;
    let server_midnight = 1_707_091_200_000;
    let mut mapper = RateMapper::new(day_ms, -10_800);
    let bar = mapper
        .map(&row(server_midnight, "100", "110", "90", "105", "5000"))
        .expect("a daily candle maps");
    assert_eq!(bar.open_time, server_midnight + 10_800_000);
    assert_eq!(bar.close_time, bar.open_time + day_ms - 1);
}

#[test]
fn volume_is_exact_and_delta_is_identically_zero() {
    // The representation decision, pinned: the terminal reports no
    // aggressor split, so delta must read as "not measured" rather than as
    // a balanced market — while the volume it *did* report stays exact.
    let mut mapper = RateMapper::new(60_000, 0);
    for reported in ["1234", "1", "0.00000001", "7"] {
        let bar = mapper
            .map(&row(0, "10", "11", "9", "10.5", reported))
            .expect("maps");
        assert_eq!(
            bar.volume(),
            dec(reported),
            "the venue's own volume survives: {reported}"
        );
        assert_eq!(bar.delta(), Decimal::ZERO, "delta cannot be measured here");
        assert_eq!(bar.trade_count, 0, "the terminal reports no count");
    }
}

#[test]
fn an_empty_candle_is_dropped_not_carried_forward() {
    // The engine's empty-interval rule: a gap is the honest record that
    // nothing traded. A bar at the previous close would invent a price.
    let mut mapper = RateMapper::new(60_000, 0);
    assert!(mapper.map(&row(0, "10", "10", "10", "10", "0")).is_none());
    assert_eq!(mapper.stats.dropped_empty, 1);
    assert_eq!(mapper.stats.mapped, 0);
}

#[test]
fn an_incoherent_row_is_dropped_and_counted() {
    let mut mapper = RateMapper::new(60_000, 0);
    // Not a number, and a price no instrument trades at.
    assert!(mapper.map(&row(0, "abc", "1", "1", "1", "1")).is_none());
    assert!(mapper.map(&row(0, "0", "1", "1", "1", "1")).is_none());
    assert!(mapper.map(&row(0, "-5", "1", "1", "1", "1")).is_none());
    // High below low, and a close outside the range it claims.
    assert!(mapper.map(&row(0, "10", "9", "11", "10", "1")).is_none());
    assert!(mapper.map(&row(0, "10", "11", "9", "12", "1")).is_none());
    // Unreadable volume.
    assert!(mapper.map(&row(0, "10", "11", "9", "10", "x")).is_none());
    assert_eq!(mapper.stats.dropped_unreadable, 6);
    assert_eq!(mapper.stats.mapped, 0);
}

#[test]
fn an_absurd_offset_saturates_instead_of_panicking() {
    // The offset comes off the wire, so it is attacker-shaped input.
    let mut mapper = RateMapper::new(i64::MAX, i64::MIN);
    let bar = mapper
        .map(&row(i64::MAX, "10", "11", "9", "10", "1"))
        .expect("maps");
    assert_eq!(bar.open_time, i64::MAX);
    assert_eq!(bar.close_time, i64::MAX);
}
