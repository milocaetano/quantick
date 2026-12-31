use super::*;

fn market(symbol: &str, description: &str) -> PluginSymbolInfoWire {
    PluginSymbolInfoWire {
        symbol: symbol.to_owned(),
        description: Some(description.to_owned()),
        exchange: None,
        tick_size: None,
    }
}

fn answered(list: Result<&Vec<PluginSymbolInfoWire>, &str>, query: &str) -> (Vec<String>, bool) {
    match answer(1, Some(query), list) {
        PluginToHostMsg::SymbolsList { symbols, error, .. } => {
            let symbols = symbols.into_iter().map(|one| one.symbol).collect();
            (symbols, error.is_some())
        }
        other => (vec![format!("{other:?}")], false),
    }
}

#[test]
fn an_answer_ranks_the_symbol_typed_is_capped_and_says_an_unread_list() {
    let list = vec![
        market("WSOLUSDT", "WSOL / USDT spot"),
        market("SOLBTC", "SOL / BTC spot"),
        market("JUPSOL", "JUPSOL / USDT spot"),
        market("SOL", "SOL perpetual"),
        market("BTCUSDT", "BTC / USDT spot"),
    ];
    let (symbols, failed) = answered(Ok(&list), "sol");
    assert_eq!(symbols, ["SOL", "SOLBTC", "WSOLUSDT", "JUPSOL"]);
    assert!(!failed);
    assert_eq!(answered(Ok(&list), "nothing"), (Vec::new(), false));
    assert_eq!(answered(Err("offline"), "sol"), (Vec::new(), true));

    let long: Vec<_> = (0..200).map(|n| market(&format!("SOL{n}"), "")).collect();
    assert_eq!(answered(Ok(&long), "sol").0.len(), MAX_ANSWERED);
}
