#[test]
fn campaign_sizes_respect_the_transports_live_receive_loop() {
    use super::ProviderKind;
    assert_eq!(ProviderKind::MetaTrader.campaign_page_size(2000), 100_000);
    assert_eq!(ProviderKind::Binance.campaign_page_size(2000), 2000);
    assert_eq!(ProviderKind::Binance.campaign_page_size(0), 1);
    assert_eq!(
        ProviderKind::Binance.campaign_page_size(usize::MAX),
        100_000
    );
}

/// Only USD-M holds its symbols to a grammar; the rest take any name.
#[test]
fn only_futures_symbols_must_carry_the_canonical_perpetual_suffix() {
    use super::ProviderKind;
    assert!(ProviderKind::BinanceFutures.canonical_symbol("BTCUSDT.p"));
    for symbol in ["BTCUSDT", "btcusdt.p", "BTCUSDT.P"] {
        assert!(!ProviderKind::BinanceFutures.canonical_symbol(symbol));
        for other in [
            ProviderKind::Binance,
            ProviderKind::Hyperliquid,
            ProviderKind::MetaTrader,
        ] {
            assert!(other.canonical_symbol(symbol), "{other:?} {symbol}");
        }
    }
}
use super::*;

/// Settings listening on `addr`, mapping `ports`.
fn listening(addr: &str, ports: &[(&str, u16)]) -> MetaTraderSettings {
    MetaTraderSettings {
        listen_addr: addr.to_string(),
        ports: ports
            .iter()
            .map(|(symbol, port)| ((*symbol).to_string(), *port))
            .collect(),
        ..MetaTraderSettings::default()
    }
}

#[test]
fn the_bridge_dial_address_comes_from_the_listen_address() {
    let at = |addr: &str| listening(addr, &[]).endpoint_for("WIN$N");
    let dialing = |addr: &str| at(addr).dial;

    assert_eq!(dialing("127.0.0.1:9100"), Some(("127.0.0.1".into(), 9100)));
    // A wildcard bind is not something a bridge can dial.
    assert_eq!(dialing("0.0.0.0:9100"), Some(("127.0.0.1".into(), 9100)));
    assert_eq!(dialing("[::]:9100"), Some(("127.0.0.1".into(), 9100)));
    // A bracketed IPv6 literal splits on the last colon, not the first.
    assert_eq!(dialing("[::1]:9100"), Some(("[::1]".into(), 9100)));

    // Nothing dial-able: the caller must not launch a bridge that cannot
    // reach us, so there is no address to hand it. The bind address is
    // still passed through verbatim, and reported by `validate`.
    for broken in ["9100", "127.0.0.1:", ":9100", "127.0.0.1:not-a-port"] {
        assert_eq!(dialing(broken), None, "{broken}");
        assert_eq!(at(broken).listen_addr, broken);
    }
}

#[test]
fn a_mapped_symbol_gets_its_own_port_and_everyone_else_the_default() {
    let settings = listening("127.0.0.1:9100", &[("XAUUSD", 9101), ("US500", 9102)]);

    let gold = settings.endpoint_for("XAUUSD");
    assert_eq!(gold.listen_addr, "127.0.0.1:9101");
    assert_eq!(gold.dial, Some(("127.0.0.1".into(), 9101)));
    assert!(gold.from_ports_map);

    // Both sides of the agreement come from one call: the port quantick
    // binds is the port the autostarted bridge is told to dial.
    let index = settings.endpoint_for("US500");
    assert_eq!(index.listen_addr, "127.0.0.1:9102");
    assert_eq!(index.dial.map(|(_, port)| port), Some(9102));

    let unmapped = settings.endpoint_for("WIN$N");
    assert_eq!(unmapped.listen_addr, "127.0.0.1:9100");
    assert!(
        !unmapped.from_ports_map,
        "it fell through to the shared default"
    );
}

#[test]
fn a_mapped_symbol_inherits_the_default_addresss_host() {
    // A deployment that binds a specific interface says so once.
    let settings = listening("0.0.0.0:9100", &[("XAUUSD", 9101)]);
    let gold = settings.endpoint_for("XAUUSD");
    assert_eq!(gold.listen_addr, "0.0.0.0:9101", "the host carries over");
    assert_eq!(
        gold.dial,
        Some(("127.0.0.1".into(), 9101)),
        "and a wildcard is still not something a bridge can dial"
    );
}

#[test]
fn a_mapped_port_survives_a_default_address_with_no_host() {
    // Only reachable by building the settings in code — `validate` refuses
    // this file. It is pinned because dropping the mapped port here would
    // discard the one thing the caller stated explicitly, in favour of an
    // address that cannot bind at all.
    let settings = listening("garbage", &[("XAUUSD", 9101)]);
    let gold = settings.endpoint_for("XAUUSD");
    assert_eq!(gold.listen_addr, "127.0.0.1:9101");
    assert_eq!(gold.dial, Some(("127.0.0.1".into(), 9101)));
    assert!(gold.from_ports_map);

    // An unmapped symbol has nothing to salvage: the bad address passes
    // through and the bind reports it.
    let other = settings.endpoint_for("WIN$N");
    assert_eq!(other.listen_addr, "garbage");
    assert_eq!(other.dial, None);
}
