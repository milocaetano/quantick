use super::*;

#[test]
fn the_shortest_declared_window_per_provider_wins() {
    let secs = Duration::from_secs;
    let declared = [
        (ProviderKind::Binance, secs(60)),
        (ProviderKind::Hyperliquid, secs(45)),
        (ProviderKind::Binance, secs(20)),
    ];
    assert_eq!(resolve(&declared, ProviderKind::Binance), secs(20));
    assert_eq!(resolve(&declared, ProviderKind::Hyperliquid), secs(45));
    assert_eq!(
        resolve(&declared, ProviderKind::BinanceFutures),
        secs(DEFAULT_IDLE_TIMEOUT_SECS)
    );
}
