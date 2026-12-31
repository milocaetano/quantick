use super::*;

#[test]
fn the_shortest_declared_window_per_provider_wins() {
    let secs = Duration::from_secs;
    let declared = [("binance", 60), ("hyperliquid", 45), ("binance", 20)]
        .map(|(id, window)| (id.to_owned(), secs(window)));
    assert_eq!(resolve(&declared, "binance"), secs(20));
    assert_eq!(resolve(&declared, "hyperliquid"), secs(45));
    assert_eq!(
        resolve(&declared, "binance-futures"),
        secs(DEFAULT_IDLE_TIMEOUT_SECS)
    );
}
