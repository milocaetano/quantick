use super::*;

#[test]
fn a_list_keeps_what_trades_names_perpetuals_and_reads_the_tick() {
    let body = r#"{"symbols":[
        {"symbol":"SOLUSDT","status":"TRADING","baseAsset":"SOL","quoteAsset":"USDT",
         "contractType":"PERPETUAL",
         "filters":[{"filterType":"PRICE_FILTER","tickSize":"0.01000000"}]},
        {"symbol":"SOLUSDT_270326","status":"TRADING","baseAsset":"SOL","quoteAsset":"USDT",
         "contractType":"CURRENT_QUARTER","filters":[]},
        {"symbol":"OLDUSDT","status":"BREAK","baseAsset":"OLD","quoteAsset":"USDT",
         "contractType":"PERPETUAL","filters":[]}]}"#;
    let row = |market| -> Vec<(String, String, Option<String>)> {
        parse(market, body)
            .unwrap_or_default()
            .into_iter()
            .map(|one| {
                let tick = one.tick_size.map(|tick| tick.to_string());
                (one.symbol, one.description.unwrap_or_default(), tick)
            })
            .collect()
    };
    let tick = Some("0.01".to_owned());
    assert_eq!(
        row(BinanceMarket::UsdM),
        [("SOLUSDT.p".into(), "SOL / USDT perpetual".into(), tick)]
    );
    let spot: Vec<String> = row(BinanceMarket::Spot).into_iter().map(|r| r.0).collect();
    assert_eq!(spot, ["SOLUSDT", "SOLUSDT_270326"]);
    assert!(parse(BinanceMarket::Spot, "no").is_err());
}
