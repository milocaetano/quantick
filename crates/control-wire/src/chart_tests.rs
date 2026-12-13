use super::*;

fn context(venue_aggressor_split: bool) -> BarProvenanceContext {
    BarProvenanceContext {
        engine_price: "venue_or_broker_trade".to_owned(),
        engine_volume: "venue_reported".to_owned(),
        engine_side: "inferred_or_derived".to_owned(),
        venue_aggressor_split,
    }
}

fn bar(trade_count: u64) -> quantick_engine::Bar {
    quantick_engine::Bar {
        open_time: 0,
        close_time: 59_999,
        open: rust_decimal::Decimal::ONE,
        high: rust_decimal::Decimal::ONE,
        low: rust_decimal::Decimal::ONE,
        close: rust_decimal::Decimal::ONE,
        buy_volume: rust_decimal::Decimal::ONE,
        sell_volume: rust_decimal::Decimal::ONE,
        trade_count,
    }
}

fn seam_bar(state: BarStateDto, context: &BarProvenanceContext) -> BarSnapshot {
    BarSnapshot::from_bar(3, &bar(9), state, 3, None, context)
}

/// MetaTrader's lead reports no trade count and no aggressor split: the
/// seam bar says its count is the prints' alone and its side the venue's
/// even split, and a bar missing the seconds before its first print is
/// partial whether it is closed or forming.
#[test]
fn a_lead_without_a_count_or_a_split_says_so() {
    let mt5 = context(false);
    let mut snapshot = seam_bar(BarStateDto::Closed, &mt5);
    snapshot.mark_venue_lead(&bar(0), &mt5);
    snapshot.mark_partial();
    let provenance = &snapshot.provenance;
    assert_eq!(
        provenance.trade_count,
        "venue_unavailable+derived_from_trades"
    );
    assert_eq!(
        provenance.aggressor_side,
        "venue_even_split_not_measured+inferred_or_derived"
    );
    assert_eq!(provenance.completeness, "partial");
    let mut forming = seam_bar(BarStateDto::InProgress, &mt5);
    forming.mark_partial();
    assert_eq!(forming.provenance.completeness, "partial");
    assert_eq!(forming.state, BarStateDto::InProgress);
}

/// Binance's klines carry the venue's own count and taker-buy split.
#[test]
fn a_lead_with_the_venue_s_count_and_split_is_reported() {
    let binance = context(true);
    let mut snapshot = seam_bar(BarStateDto::Closed, &binance);
    snapshot.mark_venue_lead(&bar(42), &binance);
    let provenance = &snapshot.provenance;
    assert_eq!(provenance.trade_count, "venue_reported+derived_from_trades");
    assert_eq!(
        provenance.aggressor_side,
        "venue_reported+inferred_or_derived"
    );
    assert_eq!(provenance.source, "venue_ohlcv+live_trades");
    assert_eq!(provenance.completeness, "complete");
}
