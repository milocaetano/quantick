use super::*;

/// A trade tick like the real B3 recording: LAST|VOLUME plus the
/// undocumented 1024 bit, and whatever aggressor bits the case needs.
fn tick(seq: u64, last: &str, volume: u64, aggressor_bits: u32) -> Tick {
    Tick {
        seq,
        time_ms: 1_784_824_300_000 + seq as i64,
        sent_ms: None,
        bid: "0".to_string(),
        ask: "0".to_string(),
        last: last.to_string(),
        volume,
        flags: flags::LAST | flags::VOLUME | 1024 | aggressor_bits,
        deals: None,
    }
}

#[test]
fn tick_rule_classifies_up_down_and_carry() {
    let mut m = TickMapper::new(SideMode::TickRule, -10_800);
    // First trade: no context yet — dropped, honestly.
    assert_eq!(
        m.map(&tick(1, "100", 1, flags::BUY)),
        MapOutcome::Dropped(DropReason::NoTickRuleContext)
    );
    // Uptick → buy (the bogus BUY flag is ignored in this mode).
    let MapOutcome::Trade { trade, source } = m.map(&tick(2, "101", 2, flags::BUY)) else {
        panic!("expected trade");
    };
    assert_eq!(trade.side, Side::Buy);
    assert_eq!(source, SideSource::TickRule);
    // Unchanged → carried buy.
    let MapOutcome::Trade { trade, source } = m.map(&tick(3, "101", 1, 0)) else {
        panic!("expected trade");
    };
    assert_eq!(trade.side, Side::Buy);
    assert_eq!(source, SideSource::Carried);
    // Downtick → sell.
    let MapOutcome::Trade { trade, source } = m.map(&tick(4, "100", 1, 0)) else {
        panic!("expected trade");
    };
    assert_eq!(trade.side, Side::Sell);
    assert_eq!(source, SideSource::TickRule);

    assert_eq!(m.stats.trades(), 3);
    assert_eq!(m.stats.dropped_no_tick_rule_context, 1);
}

#[test]
fn equal_prices_before_any_movement_are_dropped_not_guessed() {
    let mut m = TickMapper::new(SideMode::TickRule, 0);
    assert!(matches!(
        m.map(&tick(1, "100", 1, 0)),
        MapOutcome::Dropped(_)
    ));
    // Same price again: still no movement, still no side to carry.
    assert!(matches!(
        m.map(&tick(2, "100", 1, 0)),
        MapOutcome::Dropped(_)
    ));
    assert_eq!(m.stats.dropped_no_tick_rule_context, 2);
    // First movement finally classifies.
    assert!(matches!(
        m.map(&tick(3, "101", 1, 0)),
        MapOutcome::Trade {
            source: SideSource::TickRule,
            ..
        }
    ));
}

#[test]
fn flags_mode_trusts_and_refuses_flags_explicitly() {
    let mut m = TickMapper::new(SideMode::Flags, 0);
    assert!(matches!(
        m.map(&tick(1, "100", 1, flags::BUY)),
        MapOutcome::Trade { source: SideSource::ExchangeFlag, trade } if trade.side == Side::Buy
    ));
    assert!(matches!(
        m.map(&tick(2, "100", 1, flags::SELL)),
        MapOutcome::Trade { source: SideSource::ExchangeFlag, trade } if trade.side == Side::Sell
    ));
    assert_eq!(
        m.map(&tick(3, "100", 1, flags::BUY | flags::SELL)),
        MapOutcome::Dropped(DropReason::AmbiguousFlags)
    );
    assert_eq!(
        m.map(&tick(4, "100", 1, 0)),
        MapOutcome::Dropped(DropReason::NoAggressorFlag)
    );
    assert_eq!(m.stats.side_from_flag, 2);
    assert_eq!(m.stats.dropped_ambiguous_flags, 1);
    assert_eq!(m.stats.dropped_no_aggressor_flag, 1);
}

#[test]
fn quote_only_ticks_never_become_trades() {
    let mut m = TickMapper::new(SideMode::TickRule, 0);
    let quote = Tick {
        seq: 1,
        time_ms: 0,
        sent_ms: None,
        bid: "99".to_string(),
        ask: "101".to_string(),
        last: "0".to_string(),
        volume: 0,
        flags: flags::BID | flags::ASK, // no LAST
        deals: None,
    };
    assert_eq!(m.map(&quote), MapOutcome::QuoteOnly);
    assert_eq!(m.stats.quote_only, 1);
    assert_eq!(m.stats.trades(), 0);
}

#[test]
fn bad_price_and_zero_volume_are_dropped_and_counted() {
    let mut m = TickMapper::new(SideMode::TickRule, 0);
    assert_eq!(
        m.map(&tick(1, "not-a-price", 1, 0)),
        MapOutcome::Dropped(DropReason::BadPrice)
    );
    assert_eq!(
        m.map(&tick(2, "0", 1, 0)),
        MapOutcome::Dropped(DropReason::BadPrice)
    );
    assert_eq!(
        m.map(&tick(3, "100", 0, 0)),
        MapOutcome::Dropped(DropReason::ZeroVolume)
    );
    assert_eq!(m.stats.dropped_bad_price, 2);
    assert_eq!(m.stats.dropped_zero_volume, 1);
}

/// A quote tick as the Tickmill US500 recording sends them: both sides
/// priced, `last` zero, no volume, only the BID|ASK bits.
fn quote(seq: u64, bid: &str, ask: &str) -> Tick {
    Tick {
        seq,
        time_ms: 1_785_327_308_000 + seq as i64,
        sent_ms: None,
        bid: bid.to_string(),
        ask: ask.to_string(),
        last: "0.00".to_string(),
        volume: 0,
        flags: flags::BID | flags::ASK,
        deals: None,
    }
}

#[test]
fn quote_driven_prints_the_mid_at_one_unit() {
    let mut m = TickMapper::new(SideMode::TickRule, 0).with_tape(TapeKind::Quotes);
    // First quote: a price, but no movement to classify yet.
    assert_eq!(
        m.map(&quote(1, "7447.81", "7448.11")),
        MapOutcome::Dropped(DropReason::NoTickRuleContext)
    );
    // Mid rises 7447.96 → 7447.97: a buy, one unit, at the mid.
    let MapOutcome::Trade { trade, source } = m.map(&quote(2, "7447.82", "7448.12")) else {
        panic!("expected a synthetic print");
    };
    assert_eq!(trade.price, Decimal::from_str("7447.97").unwrap());
    assert_eq!(trade.quantity, Decimal::ONE);
    assert_eq!(trade.side, Side::Buy);
    assert_eq!(source, SideSource::TickRule);
    assert_eq!(trade.agg_id, 2);

    // Mid falls: a sell.
    let MapOutcome::Trade { trade, .. } = m.map(&quote(3, "7447.50", "7447.80")) else {
        panic!("expected a synthetic print");
    };
    assert_eq!(trade.side, Side::Sell);

    assert_eq!(m.stats.trades(), 2);
    assert_eq!(m.stats.trades_from_quotes, 2, "both came from quotes");
    assert_eq!(m.stats.quote_only, 0, "quotes are the data here");
}

#[test]
fn a_half_tick_mid_keeps_its_exact_decimal() {
    // An odd cent sum halves to three decimals. Rounding it to the
    // symbol's two would throw away half the resolution the quote has.
    let mut m = TickMapper::new(SideMode::TickRule, 0).with_tape(TapeKind::Quotes);
    m.map(&quote(1, "7447.80", "7448.10")); // context: mid 7447.95
    let MapOutcome::Trade { trade, .. } = m.map(&quote(2, "7447.81", "7448.10")) else {
        panic!("expected a synthetic print");
    };
    assert_eq!(trade.price, Decimal::from_str("7447.955").unwrap());
}

#[test]
fn quote_driven_needs_both_sides_of_the_quote() {
    let mut m = TickMapper::new(SideMode::TickRule, 0).with_tape(TapeKind::Quotes);
    assert_eq!(
        m.map(&quote(1, "0.00", "7448.11")),
        MapOutcome::Dropped(DropReason::MissingQuote)
    );
    assert_eq!(
        m.map(&quote(2, "7447.81", "0.00")),
        MapOutcome::Dropped(DropReason::MissingQuote)
    );
    assert_eq!(
        m.map(&quote(3, "nonsense", "7448.11")),
        MapOutcome::Dropped(DropReason::BadPrice)
    );
    assert_eq!(m.stats.dropped_missing_quote, 2);
    assert_eq!(m.stats.dropped_bad_price, 1);
    assert_eq!(m.stats.trades(), 0);
}

#[test]
fn quote_driven_ignores_flags_and_any_printed_last() {
    // Even in Flags mode, and even when a tick claims a LAST price with a
    // BUY aggressor, a quote-driven session charts the mid and infers the
    // side itself: the venue prints nothing, so there is nothing to trust.
    let mut m = TickMapper::new(SideMode::Flags, 0).with_tape(TapeKind::Quotes);
    let mut printed = quote(1, "100.00", "101.00");
    printed.last = "500.00".to_string();
    printed.volume = 42;
    printed.flags = flags::LAST | flags::VOLUME | flags::BUY;
    assert_eq!(
        m.map(&printed),
        MapOutcome::Dropped(DropReason::NoTickRuleContext)
    );

    let mut printed = quote(2, "99.00", "100.00");
    printed.last = "500.00".to_string();
    printed.volume = 42;
    printed.flags = flags::LAST | flags::VOLUME | flags::BUY;
    let MapOutcome::Trade { trade, source } = m.map(&printed) else {
        panic!("expected a synthetic print");
    };
    assert_eq!(trade.price, Decimal::from_str("99.5").unwrap());
    assert_eq!(trade.quantity, Decimal::ONE, "never the claimed volume");
    assert_eq!(trade.side, Side::Sell, "mid fell 100.5 → 99.5");
    assert_eq!(source, SideSource::TickRule);
    assert_eq!(m.stats.side_from_flag, 0);
}

#[test]
fn a_tape_venue_is_the_default_and_is_unchanged() {
    // Nothing about the printed-trade path depends on the new field: the
    // default mapper still refuses a quote outright.
    let m = TickMapper::new(SideMode::TickRule, 0);
    assert_eq!(m.tape(), TapeKind::Trades);
    let mut m = m;
    assert_eq!(m.map(&quote(1, "99.00", "101.00")), MapOutcome::QuoteOnly);
    assert_eq!(m.stats.trades_from_quotes, 0);
}

#[test]
fn timestamps_convert_server_time_to_utc() {
    // B3: server = UTC−3 → offset −10800 s. A tick stamped 16:32 BRT
    // (server epoch) must surface as 19:32 UTC.
    let mut m = TickMapper::new(SideMode::TickRule, -10_800);
    m.map(&tick(1, "100", 1, 0)); // context
    let MapOutcome::Trade { trade, .. } = m.map(&tick(2, "101", 1, 0)) else {
        panic!("expected trade");
    };
    let raw = 1_784_824_300_000 + 2;
    assert_eq!(trade.timestamp_ms, raw + 10_800_000);
}

#[test]
fn heartbeat_offset_refresh_applies_to_later_ticks() {
    let mut m = TickMapper::new(SideMode::TickRule, 0);
    m.map(&tick(1, "100", 1, 0));
    m.set_server_utc_offset_s(-3600);
    let MapOutcome::Trade { trade, .. } = m.map(&tick(2, "101", 1, 0)) else {
        panic!("expected trade");
    };
    assert_eq!(trade.timestamp_ms, (1_784_824_300_000 + 2) + 3_600_000);
}

#[test]
fn extreme_server_offset_does_not_panic() {
    // The hello's `server_utc_offset_s` comes from the bridge, which any
    // local process can impersonate. An absurd offset must not overflow the
    // i64 conversion (`offset_s * 1000`, then `time_ms - offset_ms`) and
    // panic the feed task — the arithmetic saturates instead.
    let mut m = TickMapper::new(SideMode::TickRule, i64::MAX);
    m.map(&tick(1, "100", 1, 0)); // context
    let MapOutcome::Trade { trade, .. } = m.map(&tick(2, "101", 1, 0)) else {
        panic!("expected trade");
    };
    // offset_ms saturates to i64::MAX; a positive time_ms minus it stays a
    // (large) negative in range — no panic.
    assert!(trade.timestamp_ms < 0);

    // A crafted heartbeat offset refresh must be equally safe. offset_ms
    // saturates to i64::MIN, so `time_ms - i64::MIN` saturates to i64::MAX.
    m.set_server_utc_offset_s(i64::MIN);
    let MapOutcome::Trade { trade, .. } = m.map(&tick(3, "102", 1, 0)) else {
        panic!("expected trade");
    };
    assert_eq!(trade.timestamp_ms, i64::MAX);
}

#[test]
fn agg_id_is_the_synthetic_bridge_seq() {
    let mut m = TickMapper::new(SideMode::TickRule, 0);
    m.map(&tick(7, "100", 1, 0));
    let MapOutcome::Trade { trade, .. } = m.map(&tick(8, "101", 1, 0)) else {
        panic!("expected trade");
    };
    assert_eq!(trade.agg_id, 8);
}
