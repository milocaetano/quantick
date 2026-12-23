//! Temporary black-box probe of `[broker.plugins.<id>]`. Not for merging.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;

use quantick_engine::civil::CivilDate;
use quantick_sources::config::{MapRefusal, VenueGrant};
use quantick_stores::config::{AppConfig, ConfigSource, EMBEDDED_DEFAULT, parse_config_source};
use quantick_stores::symbols_file::{self, AddedSymbols};
use rust_decimal::Decimal;

const HEAD: &str = r#"
default_feed = "binance"
default_symbol = "BTCUSDT"
[[feeds]]
id = "binance"
name = "Binance"
provider = "binance"
symbols = ["BTCUSDT"]
"#;

const B3: &str = r#"
[[feeds]]
id = "cedro-b3"
name = "Cedro"
provider = "plugin"
plugin_id = "cedro-crystal"
symbols = ["WINFUT", "WDOFUT"]
asset_families = ["WIN*", "WDO*"]
[[feeds]]
id = "mt5-b3"
name = "MT5"
provider = "metatrader"
symbols = ["WIN$N"]
asset_families = ["WIN*"]
"#;

const MAP: &str = r#"
[broker.plugins.xp.symbols]
WINFUT = { symbol = "WING27", tick = "5" }
"#;

fn load_with(text: &str, added: &Path) -> Result<AppConfig, String> {
    parse_config_source(text, &ConfigSource::Embedded, added).map_err(|error| error.to_string())
}

fn load(text: &str) -> Result<AppConfig, String> {
    load_with(text, Path::new("no-such-dir/no-added-symbols.toml"))
}

/// A config with both B3 feeds and `rest` after them.
fn b3(rest: &str) -> Result<AppConfig, String> {
    load(&format!("{HEAD}{B3}{rest}"))
}

/// An enabled `xp` with one map `entry` and extra `keys` in its table.
fn xp(keys: &str, entry: &str) -> Result<AppConfig, String> {
    b3(&format!(
        "[broker.plugins.xp]\nenabled = true\n{keys}\n[broker.plugins.xp.symbols]\n{entry}\n"
    ))
}

const ENTRY: &str = r#"WINFUT = { symbol = "WING27", tick = "5" }"#;

fn grant(config: &AppConfig) -> Option<VenueGrant> {
    config.broker.enabled_venue()
}

fn plugin(id: &str) -> Option<VenueGrant> {
    Some(VenueGrant::Plugin(id.to_owned()))
}

// ------------------------------------------------------------ one venue

/// Every combination of four venues, each left out, off, or on.
#[test]
fn no_combination_enables_two_venues() {
    let ids = ["a", "b-2", "xp"];
    let (mut none, mut one, mut refused) = (0, 0, 0);
    for code in 0..81_u32 {
        let state = |index: u32| code / 3_u32.pow(index) % 3;
        let mut text = String::new();
        let mut on = Vec::new();
        if state(0) > 0 {
            text += &format!("[broker.metatrader]\nenabled = {}\n", state(0) == 2);
        }
        if state(0) == 2 {
            on.push(VenueGrant::MetaTrader);
        }
        for (index, id) in (1..).zip(ids) {
            if state(index) > 0 {
                text += &format!(
                    "[broker.plugins.{id}]\nenabled = {}\nsymbols = {{ {ENTRY} }}\n",
                    state(index) == 2
                );
            }
            if state(index) == 2 {
                on.push(VenueGrant::Plugin(id.to_owned()));
            }
        }
        let loaded = b3(&text);
        match on.as_slice() {
            [] => {
                assert_eq!(grant(&loaded.unwrap()), None, "{text}");
                none += 1;
            }
            [only] => {
                assert_eq!(grant(&loaded.unwrap()).as_ref(), Some(only), "{text}");
                one += 1;
            }
            several => {
                let error = loaded.unwrap_err();
                for venue in several {
                    let key = match venue {
                        VenueGrant::MetaTrader => "broker.metatrader.enabled".to_owned(),
                        VenueGrant::Plugin(id) => format!("broker.plugins.{id}.enabled"),
                    };
                    assert!(error.contains(&key), "{key} not in: {error}");
                }
                refused += 1;
            }
        }
    }
    assert_eq!((none, one, refused), (16, 32, 33));
}

#[test]
fn nothing_but_enabled_true_turns_a_venue_on() {
    for keys in [
        "",
        "enabled = false",
        "allow_agent_orders = true",
        "treat_as_real = false\nprice_check = false",
        "binary_sha256 = \"0000000000000000000000000000000000000000000000000000000000000000\"",
    ] {
        let config = b3(&format!("[broker.plugins.xp]\n{keys}\n{MAP}")).unwrap();
        assert_eq!(grant(&config), None, "{keys}");
        assert!(!config.broker.plugins["xp"].enabled);
    }
    // A misspelled section is not this section: it turns nothing on.
    for table in [
        "broker_plugins.xp",
        "Broker.plugins.xp",
        "brokers.metatrader",
    ] {
        let config = b3(&format!("[{table}]\nenabled = true\n")).unwrap();
        assert_eq!(grant(&config), None, "{table}");
    }
    // An installed market-data plugin's feed grants nothing by itself.
    assert_eq!(grant(&b3("").unwrap()), None);
    for text in [
        format!("[broker.plugins.xp]\nenabled = \"true\"\n{MAP}"),
        format!("[broker.plugins.xp]\nenabled = 1\n{MAP}"),
        format!("[broker.plugins.xp]\nenabled = []\n{MAP}"),
        format!("[broker.plugins.xp]\nEnabled = true\n{MAP}"),
        format!("[broker.plugins.xp]\nenabled = false\nenabled = true\n{MAP}"),
        format!("[[broker.plugins.xp]]\nenabled = true\n{MAP}"),
        "[broker]\nenabled = true\n".to_owned(),
        "[broker.plugins]\nenabled = true\n".to_owned(),
        "[broker.plugins]\nxp = true\n".to_owned(),
        "[broker.plugin.xp]\nenabled = true\n".to_owned(),
        "[broker.xp]\nenabled = true\n".to_owned(),
    ] {
        assert!(b3(&text).is_err(), "{text}");
    }
}

#[test]
fn every_spelling_of_one_grant_reads_the_same_and_bad_ids_are_refused() {
    let table = xp("", ENTRY).unwrap();
    assert_eq!(grant(&table), plugin("xp"));
    let inline = b3(&format!(
        "[broker]\nplugins.xp = {{ enabled = true, symbols = {{ {ENTRY} }} }}\n"
    ))
    .unwrap();
    assert_eq!(inline.broker, table.broker);
    for id in [
        "\"XP\"", "\"xp \"", "\" xp\"", "\"\"", "\"x--p\"", "\"x p\"", "x_p", "\"-xp\"",
    ] {
        for enabled in [true, false] {
            let text =
                format!("[broker.plugins.{id}]\nenabled = {enabled}\nsymbols = {{ {ENTRY} }}\n");
            assert!(b3(&text).is_err(), "{text}");
        }
    }
}

// --------------------------------------------------------- unknown keys

#[test]
fn unknown_keys_are_refused_by_name_at_every_level() {
    for (key, loaded) in [
        ("metatrder", b3("[broker.metatrder]\nenabled = true\n")),
        ("price_chek", xp("price_chek = false", ENTRY)),
        ("treat_as_demo", xp("treat_as_demo = true", ENTRY)),
        ("account", xp("account = 1", ENTRY)),
        ("exec_port", xp("exec_port = 9000", ENTRY)),
        (
            "untill",
            xp(
                "",
                r#"WINFUT = { symbol = "WING27", tick = "5", untill = "2026-12-16" }"#,
            ),
        ),
        (
            "Until",
            xp(
                "",
                r#"WINFUT = { symbol = "WING27", tick = "5", Until = "2026-12-16" }"#,
            ),
        ),
        (
            "feed",
            xp(
                "",
                r#"WINFUT = { symbol = "WING27", tick = "5", feed = "cedro-b3" }"#,
            ),
        ),
        ("plugins", b3("[broker.metatrader]\nplugins = {}\n")),
    ] {
        let error = loaded.expect_err(key);
        assert!(error.contains(key), "{key} not named: {error}");
    }
    // Off or on makes no difference.
    let off = format!("[broker.plugins.xp]\nenabled = false\nprice_chek = false\n{MAP}");
    assert!(b3(&off).is_err());
}

#[test]
fn an_entry_needs_a_symbol_and_a_positive_tick() {
    for entry in [
        r#"WINFUT = "WING27""#,
        "WINFUT = {}",
        r#"WINFUT = { symbol = "WING27" }"#,
        r#"WINFUT = { tick = "5" }"#,
        r#"WINFUT = { symbol = "WING27", tick = "0" }"#,
        r#"WINFUT = { symbol = "WING27", tick = "-5" }"#,
        r#"WINFUT = { symbol = "WING27", tick = "" }"#,
        r#"WINFUT = { symbol = "WING27", tick = "five" }"#,
        r#"WINFUT = { symbol = "WING27", tick = nan }"#,
        r#"WINFUT = { symbol = "WING27", tick = inf }"#,
        r#"WINFUT = { symbol = "", tick = "5" }"#,
        r#"WINFUT = { symbol = " WING27", tick = "5" }"#,
        r#"WINFUT = { symbol = "WING27 ", tick = "5" }"#,
        r#""WINFUT " = { symbol = "WING27", tick = "5" }"#,
        r#""" = { symbol = "WING27", tick = "5" }"#,
        "",
    ] {
        assert!(xp("", entry).is_err(), "{entry}");
    }
    let twice = format!("{ENTRY}\nWINFUT = {{ symbol = \"WINJ27\", tick = \"5\" }}");
    assert!(xp("", &twice).is_err(), "one chart symbol mapped twice");
}

#[test]
fn a_tick_reads_exactly_quoted_or_not() {
    for (written, expected) in [
        ("\"5\"", "5"),
        ("5", "5"),
        ("5.0", "5"),
        ("\"0.5\"", "0.5"),
        ("0.1", "0.1"),
        ("0.01", "0.01"),
        ("0.00001", "0.00001"),
        ("\"0.00000001\"", "0.00000001"),
    ] {
        let config = xp(
            "",
            &format!("WINFUT = {{ symbol = \"WING27\", tick = {written} }}"),
        )
        .unwrap();
        let (_, mapped) = config.broker.plugins["xp"].symbols.iter().next().unwrap();
        assert_eq!(
            mapped.tick,
            expected.parse::<Decimal>().unwrap(),
            "{written}"
        );
    }
}

#[test]
fn numeric_limits_hold_at_their_edges() {
    let digits = |count: usize, digit: &str| format!("binary_sha256 = \"{}\"", digit.repeat(count));
    for (keys, accepted) in [
        ("stop_limit_offset_ticks = 0".to_owned(), false),
        ("stop_limit_offset_ticks = 1".to_owned(), true),
        ("stop_limit_offset_ticks = 1000".to_owned(), true),
        ("stop_limit_offset_ticks = 1001".to_owned(), false),
        ("stop_limit_offset_ticks = -1".to_owned(), false),
        ("stop_limit_offset_ticks = 4294967336".to_owned(), false),
        ("stop_limit_offset_ticks = 40.0".to_owned(), false),
        ("max_price_gap_percent = 0".to_owned(), false),
        ("max_price_gap_percent = -1".to_owned(), false),
        ("max_price_gap_percent = 0.01".to_owned(), true),
        ("max_price_gap_percent = 10".to_owned(), true),
        ("max_price_gap_percent = 10.0001".to_owned(), false),
        ("max_price_gap_percent = \"10.0001\"".to_owned(), false),
        ("max_price_gap_percent = inf".to_owned(), false),
        ("max_price_gap_percent = nan".to_owned(), false),
        (digits(64, "a"), true),
        (digits(64, "F"), true),
        (digits(63, "a"), false),
        (digits(65, "a"), false),
        (digits(64, "g"), false),
        (digits(32, "\u{e9}"), false),
        (digits(0, "a"), false),
    ] {
        let loaded = xp(&keys, ENTRY);
        assert_eq!(loaded.is_ok(), accepted, "{keys}: {:?}", loaded.err());
        // The same limits hold for a plugin that is off.
        let off = b3(&format!("[broker.plugins.xp]\n{keys}\n{MAP}"));
        assert_eq!(off.is_ok(), accepted, "off, {keys}");
    }
}

// ---------------------------------------------------------------- until

fn dated(until: &str) -> Result<AppConfig, String> {
    xp(
        "",
        &format!("WINFUT = {{ symbol = \"WING27\", tick = \"5\", until = {until} }}"),
    )
}

#[test]
fn until_includes_its_day_and_refuses_the_next() {
    for (until, last, next) in [
        ("2026-12-16", (2026, 12, 16), (2026, 12, 17)),
        ("2026-12-31", (2026, 12, 31), (2027, 1, 1)),
        ("2027-02-28", (2027, 2, 28), (2027, 3, 1)),
        ("2028-02-28", (2028, 2, 28), (2028, 2, 29)),
        ("2028-02-29", (2028, 2, 29), (2028, 3, 1)),
    ] {
        let config = dated(&format!("\"{until}\"")).unwrap();
        let symbols = &config.broker.plugins["xp"].symbols;
        let on = |(year, month, day): (i64, i64, i64)| {
            symbols
                .resolve("WINFUT", CivilDate::from_ymd(year, month, day))
                .map(|mapped| mapped.symbol.clone())
        };
        assert_eq!(on((2020, 1, 1)), Ok("WING27".to_owned()), "{until}");
        assert_eq!(on(last), Ok("WING27".to_owned()), "{until}");
        assert_eq!(on(next), Err(MapRefusal::Expired), "{until}");
        assert_eq!(on((2999, 1, 1)), Err(MapRefusal::Expired), "{until}");
    }
    let forever = xp("", ENTRY).unwrap();
    let far = CivilDate::from_ymd(2999, 1, 1);
    assert!(
        forever.broker.plugins["xp"]
            .symbols
            .resolve("WINFUT", far)
            .is_ok()
    );
}

#[test]
fn until_refuses_what_is_not_a_day() {
    for until in [
        "\"2026-02-29\"",
        "\"2026-13-01\"",
        "\"2026-00-10\"",
        "\"2026-04-31\"",
        "\"16/12/2026\"",
        "\"2026-12\"",
        "\"2026-12-16T10:00:00\"",
        "\"20261216\"",
        "\"\"",
        "\"never\"",
        "2026-12-16",
        "20261216",
        "true",
    ] {
        let error = dated(until).expect_err(until);
        assert!(!error.is_empty());
    }
}

/// The refusal says the date must be written `YYYY-MM-DD`: a year with a digit
/// too many must not become a mapping that never lapses.
#[test]
fn until_with_a_five_digit_year_is_refused() {
    let read = dated("\"20261-12-16\"");
    let far = CivilDate::from_ymd(9999, 1, 1);
    let lapsed = read.as_ref().map(|config| {
        config.broker.plugins["xp"]
            .symbols
            .resolve("WINFUT", far)
            .is_err()
    });
    assert!(
        read.is_err(),
        "accepted; lapsed by the year 9999: {lapsed:?}"
    );
}

/// A date no calendar holds must be refused, not panic.
#[test]
fn until_with_an_enormous_year_is_refused_without_a_panic() {
    let read = std::panic::catch_unwind(|| dated("\"9223372036854775807-01-01\"").is_err());
    assert!(matches!(read, Ok(true)), "refused = {read:?}");
}

// --------------------------------------------------------- exact symbols

#[test]
fn a_chart_symbol_in_another_case_or_with_spaces_is_not_matched() {
    let config = xp("", ENTRY).unwrap();
    let symbols = &config.broker.plugins["xp"].symbols;
    let today = CivilDate::from_ymd(2026, 12, 23);
    assert_eq!(symbols.resolve("WINFUT", today).unwrap().symbol, "WING27");
    for near in [
        "winfut", "WinFut", "WINFUT ", " WINFUT", "WINFUT\t", "WIN FUT", "WINFU", "WINFUT1", "WIN",
        "WIN*", "WING27", "WDOFUT", "",
    ] {
        assert_eq!(
            symbols.resolve(near, today),
            Err(MapRefusal::Unmapped),
            "{near:?}"
        );
    }
}

#[test]
fn a_map_key_that_no_feed_spells_that_way_is_refused_by_name() {
    for chart in ["winfut", "WinFut", "WIN FUT", "WINFUT1", "WIN*", "WINZ26"] {
        let entry = format!("\"{chart}\" = {{ symbol = \"WING27\", tick = \"5\" }}");
        let error = xp("", &entry).unwrap_err();
        assert!(error.contains(&format!("'{chart}'")), "{chart}: {error}");
        assert!(error.contains("'WING27'"), "{chart}: {error}");
    }
}

#[test]
fn an_execution_symbol_in_another_case_is_refused() {
    for execution in ["wing27", "Wing27", "wINFUT"] {
        let entry = format!("WINFUT = {{ symbol = \"{execution}\", tick = \"5\" }}");
        let error = xp("", &entry).unwrap_err();
        assert!(error.contains("'WINFUT'"), "{error}");
        assert!(error.contains(&format!("'{execution}'")), "{error}");
    }
}

// ------------------------------------------------------------ one asset

#[test]
fn a_map_onto_another_asset_is_refused_naming_both_symbols() {
    for (chart, execution) in [
        ("WINFUT", "WDOG27"),
        ("WDOFUT", "WING27"),
        ("WIN$N", "WDOG27"),
        ("BTCUSDT", "WING27"),
        ("WINFUT", "BTCUSDT"),
        ("WINFUT", "WI"),
    ] {
        let entry = format!("\"{chart}\" = {{ symbol = \"{execution}\", tick = \"5\" }}");
        let error = xp("", &entry).unwrap_err();
        assert!(error.contains(&format!("'{chart}'")), "{error}");
        assert!(error.contains(&format!("'{execution}'")), "{error}");
    }
    // One wrong entry among right ones is still found.
    let mixed = format!("{ENTRY}\nWDOFUT = {{ symbol = \"WING27\", tick = \"5\" }}");
    let error = xp("", &mixed).unwrap_err();
    assert!(
        error.contains("'WDOFUT'") && error.contains("'WING27'"),
        "{error}"
    );
}

#[test]
fn both_feeds_reach_one_lock_asset_when_both_declare_the_family() {
    let entries = format!("{ENTRY}\n\"WIN$N\" = {{ symbol = \"WING27\", tick = \"5\" }}");
    let config = xp("", &entries).unwrap();
    let lock = config.market_asset("cedro-b3", "WINFUT");
    assert_eq!(lock, "WIN*");
    for (feed, symbol) in [
        ("mt5-b3", "WIN$N"),
        ("cedro-b3", "WING27"),
        ("mt5-b3", "WING27"),
    ] {
        assert_eq!(config.market_asset(feed, symbol), lock, "{feed} {symbol}");
    }
    assert_ne!(config.market_asset("cedro-b3", "WDOFUT"), lock);
    let today = CivilDate::from_ymd(2026, 12, 23);
    for chart in ["WINFUT", "WIN$N"] {
        let mapped = config.broker.plugins["xp"].symbols.resolve(chart, today);
        assert_eq!(mapped.unwrap().symbol, "WING27");
    }
}

/// Drop one feed's family, or give it another one: the contract would have two
/// daily loss limits, so the config must not load.
#[test]
fn one_contract_with_two_lock_assets_is_refused() {
    let entries = format!(
        "[broker.plugins.xp]\nenabled = true\n[broker.plugins.xp.symbols]\n{ENTRY}\n\
         \"WIN$N\" = {{ symbol = \"WING27\", tick = \"5\" }}\n"
    );
    let mt5_family = "symbols = [\"WIN$N\"]\nasset_families = [\"WIN*\"]";
    assert!(B3.contains(mt5_family));
    for families in [
        "[]",
        "[\"WIN$*\"]",
        "[\"WI*\"]",
        "[\"W*\", \"WIN*\", \"WIN$*\"]",
    ] {
        let feeds = B3.replace(
            mt5_family,
            &format!("symbols = [\"WIN$N\"]\nasset_families = {families}"),
        );
        let error = load(&format!("{HEAD}{feeds}{entries}")).unwrap_err();
        // Either chart symbol may be the one named: both trade the contract.
        assert!(
            error.contains("'WIN$N'") || error.contains("'WINFUT'"),
            "{error}"
        );
        assert!(error.contains("'WING27'"), "{error}");
        assert!(error.contains("'mt5-b3'"), "{error}");
    }
    assert!(load(&format!("{HEAD}{B3}{entries}")).is_ok());
}

/// The map names no feed, so a second feed offering the same chart symbol
/// without the family has to stop the load too, in either order.
#[test]
fn every_feed_offering_the_chart_symbol_is_checked() {
    let second = "[[feeds]]\nid = \"other\"\nname = \"Other\"\nprovider = \"plugin\"\n\
                  plugin_id = \"other\"\nsymbols = [\"WINFUT\"]\n";
    let grant = format!("[broker.plugins.xp]\nenabled = true\n{MAP}");
    for text in [
        format!("{HEAD}{B3}{second}{grant}"),
        format!("{HEAD}{second}{B3}{grant}"),
    ] {
        let error = load(&text).unwrap_err();
        assert!(error.contains("'other'"), "{error}");
        assert!(
            error.contains("'WINFUT'") && error.contains("'WING27'"),
            "{error}"
        );
    }
    let with_family = format!("{second}asset_families = [\"WIN*\"]\n");
    assert!(load(&format!("{HEAD}{B3}{with_family}{grant}")).is_ok());
}

/// A symbol the trader added later on a feed without the family: the app still
/// starts, without that addition, and the grant is untouched.
#[test]
fn an_added_symbol_that_breaks_the_map_is_dropped_not_loaded() {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("probe-added.toml");
    let grant_text = format!("{HEAD}{B3}[broker.plugins.xp]\nenabled = true\n{MAP}");
    let load_added = |feed: &str, symbol: &str| {
        let mut added = AddedSymbols::default();
        assert!(added.add(feed, symbol));
        symbols_file::save(&path, &added).unwrap();
        load_with(&grant_text, &path).unwrap()
    };
    let offers = |config: &AppConfig, id: &str, symbol: &str| {
        let feed = config.feeds.iter().find(|feed| feed.id == id).unwrap();
        feed.symbols.iter().any(|offered| offered == symbol)
    };
    let harmless = load_added("binance", "ETHUSDT");
    let harmful = load_added("binance", "WINFUT");
    let _ = std::fs::remove_file(&path);
    assert!(offers(&harmless, "binance", "ETHUSDT"));
    assert!(!offers(&harmful, "binance", "WINFUT"));
    assert_eq!(grant(&harmful), plugin("xp"));
}

// ------------------------------------------------------- existing configs

#[test]
fn the_shipped_config_loads_with_every_venue_off() {
    let config = load(EMBEDDED_DEFAULT).unwrap();
    let file = include_str!("../../ui-egui/config/feeds.toml");
    assert_eq!(load(file).unwrap(), config);
    assert_eq!(grant(&config), None);
    assert!(config.broker.plugins.is_empty());
    let mt5 = &config.broker.metatrader;
    assert!(!mt5.enabled && !mt5.allow_agent_orders);
    assert_eq!(
        (mt5.exec_port, mt5.magic, mt5.deviation_points),
        (9180, 7_710_001, 10)
    );
    assert_eq!(
        mt5.exec_bridge_command,
        ["python", "bridge/mt5/quantick_bridge_exec.py"]
    );
    assert_eq!(mt5.halt_file, None);
    // The section left out altogether reads the same.
    assert_eq!(load(HEAD).unwrap().broker, config.broker);
}

#[test]
fn a_config_with_only_metatrader_loads_as_before() {
    let config = b3(
        "[broker.metatrader]\nenabled = true\nexec_port = 9555\nmagic = 42\n\
         deviation_points = 3\nallow_agent_orders = true\nexec_bridge_command = []\n\
         halt_file = \"stop.halt\"\n",
    )
    .unwrap();
    assert_eq!(grant(&config), Some(VenueGrant::MetaTrader));
    assert!(config.broker.plugins.is_empty());
    let mt5 = &config.broker.metatrader;
    assert!(mt5.enabled && mt5.allow_agent_orders);
    assert_eq!(
        (mt5.exec_port, mt5.magic, mt5.deviation_points),
        (9555, 42, 3)
    );
    assert!(mt5.exec_bridge_command.is_empty());
    assert_eq!(mt5.halt_file.as_deref(), Some(Path::new("stop.halt")));
    // Its own refusals still stand.
    for bad in ["exec_port = 0", "magic = 0", "deviation_points = 10001"] {
        assert!(
            b3(&format!("[broker.metatrader]\n{bad}\n")).is_err(),
            "{bad}"
        );
    }
}
