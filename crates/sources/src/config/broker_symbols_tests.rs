use super::*;

fn map(text: &str) -> SymbolMap {
    toml::from_str(text).expect("the map parses")
}

fn day(text: &str) -> CivilDate {
    parse_iso_date(text).expect("test day")
}

#[test]
fn a_symbol_resolves_through_its_last_day_and_only_when_listed() {
    let map = map(r#"
        WINFUT = { symbol = "WING27", tick = "5", until = "2027-02-17" }
        BTCUSDT = { symbol = "BTCUSD", tick = "0.10" }
    "#);
    let (expired, unmapped) = (Err(MapRefusal::Expired), Err(MapRefusal::Unmapped));
    let cases = [
        ("WINFUT", "2026-12-23", Ok("WING27")),
        ("WINFUT", "2027-02-17", Ok("WING27")),
        ("WINFUT", "2027-02-18", expired),
        ("BTCUSDT", "2099-01-01", Ok("BTCUSD")),
        ("WDOFUT", "2026-12-23", unmapped),
        ("winfut", "2026-12-23", unmapped),
        ("WING27", "2026-12-23", unmapped),
    ];
    for (chart, today, expected) in cases {
        let resolved = map.resolve(chart, day(today));
        let symbol = resolved.map(|mapped| mapped.symbol.as_str());
        assert_eq!(symbol, expected, "{chart} on {today}");
    }
    let bitcoin = map.resolve("BTCUSDT", day("2026-12-23")).expect("mapped");
    assert_eq!(bitcoin.tick, Decimal::new(10, 2));
}

#[test]
fn each_refusal_names_the_table() {
    for refusal in [MapRefusal::Unmapped, MapRefusal::Expired] {
        assert!(
            refusal.sentence().contains("[broker.plugins.<id>.symbols]"),
            "{refusal:?}"
        );
        assert_eq!(refusal.to_string(), refusal.sentence());
    }
}

#[test]
fn an_entry_that_does_not_read_is_refused() {
    let cases = [
        (
            "symbol = 'B', tick = '1', until = '2027-02-30'",
            "2027-02-30",
        ),
        (
            "symbol = 'B', tick = '1', until = '17/02/2027'",
            "17/02/2027",
        ),
        (
            "symbol = 'B', tick = '1', expires = '2027-02-17'",
            "expires",
        ),
        ("symbol = 'B'", "tick"),
        ("tick = '1'", "symbol"),
    ];
    for (entry, named) in cases {
        let read = toml::from_str::<SymbolMap>(&format!("A = {{ {entry} }}"));
        let error = read.expect_err(entry);
        let error = error.message();
        assert!(error.contains(named), "{entry}: {error}");
    }
}
