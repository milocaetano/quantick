use super::*;

fn code(text: &str) -> Currency {
    Currency::new(text).expect("test currency")
}

#[test]
fn a_store_round_trips_through_its_text_in_order() {
    let mut store = RateStore::default();
    let day = parse_iso_date("2026-11-20").expect("day");
    assert!(store.insert(
        code("USDT"),
        code("BRL"),
        day.offset_days(1),
        Decimal::new(58, 1)
    ));
    assert!(store.insert(code("USDT"), code("BRL"), day, Decimal::new(58_123, 4)));
    let text = store.to_text();
    assert_eq!(
        text,
        "# quantick-rates v1\n2026-11-20,USDT,BRL,5.8123\n2026-11-21,USDT,BRL,5.8\n"
    );
    assert_eq!(RateStore::parse(&text), Ok(store.clone()));
    assert_eq!(
        store.get(&code("USDT"), &code("BRL"), day),
        Some(Decimal::new(58_123, 4))
    );
    assert_eq!(
        store.get(&code("BRL"), &code("USDT"), day),
        None,
        "never inverted here"
    );
    assert_eq!(
        store.get(&code("USDT"), &code("BRL"), day.offset_days(2)),
        None
    );
}

#[test]
fn a_line_that_is_not_a_rate_is_named() {
    for bad in [
        "2026-02-30,USDT,BRL,5",
        "2026-11-20,USDT,BRL",
        "2026-11-20,USDT,BRL,0",
        "2026-11-20,BRL,BRL,1",
        "2026-11-20,USDT,,5",
        "2026-11-20,USDT,BRL,five",
    ] {
        let error = RateStore::parse(&format!("{RATES_HEADER}\n\n{bad}\n")).unwrap_err();
        assert!(error.to_string().starts_with("line 3:"), "{bad}: {error}");
    }
}
