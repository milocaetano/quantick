use super::*;

#[test]
fn opening_history_seeds_reconnects_but_does_not_fill_unseen_holes() {
    let mut ids = RecentTradeIds::with_window(4);
    for id in [100, 102, 103] {
        assert_eq!(ids.observe(id), TradeAdmission::Accept);
    }
    assert_eq!(ids.observe(102), TradeAdmission::Duplicate);
    assert_eq!(ids.observe(101), TradeAdmission::Accept);
    assert_eq!(ids.observe(101), TradeAdmission::Duplicate);
    assert_eq!(ids.observe(99), TradeAdmission::TooOld);
    assert_eq!(ids.observe(104), TradeAdmission::Accept);
    assert_eq!(ids.observe(100), TradeAdmission::TooOld);
    assert_eq!(ids.observe(102), TradeAdmission::Duplicate);
}

#[test]
fn jumps_wraps_zero_and_maximum_id_preserve_the_bounded_contract() {
    let mut ids = RecentTradeIds::with_window(4);
    assert_eq!(ids.observe(0), TradeAdmission::Accept);
    assert_eq!(ids.observe(0), TradeAdmission::Duplicate);
    assert_eq!(ids.observe(u64::MAX), TradeAdmission::Accept);
    assert_eq!(ids.observe(u64::MAX - 3), TradeAdmission::Accept);
    assert_eq!(ids.observe(u64::MAX - 4), TradeAdmission::TooOld);
    assert_eq!(ids.observe(u64::MAX), TradeAdmission::Duplicate);
    assert_eq!(ids.slots.len(), 4);
}

#[test]
fn markets_have_independent_id_ownership() {
    let mut spot = RecentTradeIds::default();
    let mut perpetual = RecentTradeIds::default();
    assert_eq!(spot.observe(42), TradeAdmission::Accept);
    assert_eq!(perpetual.observe(42), TradeAdmission::Accept);
    assert_eq!(spot.observe(42), TradeAdmission::Duplicate);
}
