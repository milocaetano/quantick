use super::*;

fn sample_manifest() -> PluginManifest {
    PluginManifest {
        recovery_hint: PLUGIN_RECOVERY_HINT.to_owned(),
        opening_look: None,
        history_page_size: None,
        may_count_deals: true,
        starting_capabilities: PluginCapabilitiesWire::default(),
        feeds: Vec::new(),
        schema: PLUGIN_MANIFEST_SCHEMA_V1,
        id: "cedro-b3".to_string(),
        name: "Cedro Crystal Data".to_string(),
        short_name: "CED".to_string(),
        chip: 'C',
        version: "0.1.0".to_string(),
        description: "B3 market data via Cedro Crystal Data.".to_string(),
        capabilities: vec![PluginCapabilityKind::MarketData],
        command: vec!["quantick-plugin-cedro".to_string()],
        single_connection: true,
        bridged: false,
        default_symbols: vec!["WINZ26".to_string(), "WDOZ26".to_string()],
        asset_families: vec!["WIN*".to_string(), "WDO*".to_string()],
        screen: Vec::new(),
        icon: String::new(),
        settings: Vec::new(),
        replay: None,
    }
}

#[test]
fn valid_manifest_passes_validation_and_toml_roundtrip() {
    let manifest = sample_manifest();
    assert!(manifest.validate().is_ok());

    let raw = toml::to_string(&manifest).expect("manifest serializes to toml");
    let parsed: PluginManifest = toml::from_str(&raw).expect("manifest parses from toml");
    assert_eq!(parsed, manifest);
    assert!(parsed.validate().is_ok());
}

#[test]
fn a_replay_table_takes_a_program_and_no_scripts() {
    let replaying = |command: &[&str]| {
        let mut manifest = sample_manifest();
        manifest.replay = Some(PluginReplay {
            command: command.iter().map(|part| part.to_string()).collect(),
        });
        manifest
    };
    assert!(replaying(&["some-program", "replay"]).validate().is_ok());
    for refused in [&[] as &[&str], &[" "]] {
        assert!(replaying(refused).validate().is_err(), "{refused:?}");
    }
    let mut scripts = replaying(&["some-program"]);
    scripts.capabilities = vec![PluginCapabilityKind::Scripts];
    scripts.command = Vec::new();
    assert!(scripts.validate().is_err());
}

#[test]
fn manifest_validation_refuses_bad_schema_ids_and_commands() {
    let mut wrong_schema = sample_manifest();
    wrong_schema.schema = 2;
    assert!(wrong_schema.validate().is_err());

    for bad_id in [
        "",
        "Cedro",
        "cedro_b3",
        "-cedro",
        "cedro-",
        "cedro--b3",
        "cedro b3",
    ] {
        let mut m = sample_manifest();
        m.id = bad_id.to_string();
        assert!(m.validate().is_err(), "expected refusal for id '{bad_id}'");
    }

    let mut empty_name = sample_manifest();
    empty_name.name = "   ".to_string();
    assert!(empty_name.validate().is_err());

    let mut empty_short = sample_manifest();
    empty_short.short_name = String::new();
    assert!(empty_short.validate().is_err());

    let mut bad_chip = sample_manifest();
    bad_chip.chip = ' ';
    assert!(bad_chip.validate().is_err());

    let mut empty_version = sample_manifest();
    empty_version.version = String::new();
    assert!(empty_version.validate().is_err());

    let mut no_caps = sample_manifest();
    no_caps.capabilities.clear();
    assert!(no_caps.validate().is_err());

    let mut empty_cmd = sample_manifest();
    empty_cmd.command.clear();
    assert!(empty_cmd.validate().is_err());

    let mut blank_cmd = sample_manifest();
    blank_cmd.command = vec!["  ".to_string()];
    assert!(blank_cmd.validate().is_err());

    let mut padded_symbol = sample_manifest();
    padded_symbol.default_symbols = vec![" WINZ26 ".to_string()];
    assert!(padded_symbol.validate().is_err());

    for family in ["", " WIN* "] {
        let mut bad_family = sample_manifest();
        bad_family.asset_families = vec![family.to_string()];
        let error = bad_family.validate().expect_err(family).to_string();
        assert!(error.contains("asset family"), "'{family}': {error}");
    }
}

#[test]
fn host_to_plugin_messages_roundtrip_json() {
    let messages = vec![
        HostToPluginMsg::Ping { seq: 42 },
        HostToPluginMsg::SubscribeTape {
            symbol: "WINZ26".to_string(),
            backfill_count: Some(500),
        },
        HostToPluginMsg::UnsubscribeTape {
            symbol: "WINZ26".to_string(),
        },
        HostToPluginMsg::SubscribeBook {
            symbol: "WINZ26".to_string(),
            depth: Some(20),
        },
        HostToPluginMsg::UnsubscribeBook {
            symbol: "WINZ26".to_string(),
        },
        HostToPluginMsg::FetchOhlcv {
            request_id: 7,
            symbol: "WINZ26".to_string(),
            interval_ms: 60_000,
            span_ms: 86_400_000,
            before_ms: Some(1_700_000_000_000),
        },
        HostToPluginMsg::LoadOlder {
            request_id: 8,
            symbol: "WINZ26".to_string(),
            before_ms: 1_700_000_000_000,
            count: 1000,
        },
        HostToPluginMsg::ListSymbols {
            request_id: 9,
            query: Some("WIN".to_string()),
        },
        HostToPluginMsg::Shutdown,
    ];

    for msg in messages {
        let json = serde_json::to_string(&msg).expect("serialize host msg");
        assert!(json.contains("\"type\":\""), "missing type tag in {json}");
        let decoded: HostToPluginMsg = serde_json::from_str(&json).expect("deserialize host msg");
        assert_eq!(decoded, msg);
    }
}

#[test]
fn plugin_to_host_messages_roundtrip_json() {
    let sample_trade = PluginTradeWire {
        timestamp_ms: 1_700_000_000_123,
        price: Decimal::new(131_250, 0),
        quantity: Decimal::new(5, 0),
        side: PluginTradeSide::Buy,
        trade_id: Some("t-1".to_string()),
        deal_count: Some(100),
    };
    let sample_level = PluginBookLevelWire {
        price: Decimal::new(131_255, 0),
        quantity: Decimal::new(12, 0),
    };
    let sample_candle = PluginCandleWire {
        open_time_ms: 1_700_000_000_000,
        close_time_ms: 1_700_000_059_999,
        open: Decimal::new(131_200, 0),
        high: Decimal::new(131_300, 0),
        low: Decimal::new(131_150, 0),
        close: Decimal::new(131_250, 0),
        volume: Decimal::new(250, 0),
        buy_volume: Some(Decimal::new(140, 0)),
        sell_volume: Some(Decimal::new(110, 0)),
        trade_count: Some(45),
    };

    let messages = vec![
        PluginToHostMsg::Hello {
            protocol: PLUGIN_PROTOCOL_VERSION_V1,
            plugin_id: "cedro-b3".to_string(),
            version: "0.1.0".to_string(),
            secret: "s3cr3t".to_string(),
            data_mode: PluginDataMode::Realtime,
            capabilities: PluginCapabilitiesWire {
                book_capture: true,
                traded_volume: true,
                ..PluginCapabilitiesWire::default()
            },
            execution: None,
        },
        PluginToHostMsg::Pong { seq: 42 },
        PluginToHostMsg::Notice {
            level: PluginNoticeLevel::Attention,
            symbol: Some("WINZ26".to_string()),
            headline: Some("Authentication failed".to_string()),
            next_step: Some("Check credentials in plugin config.".to_string()),
            unlisted: None,
        },
        PluginToHostMsg::SymbolCapabilities {
            symbol: "WINZ26".to_string(),
            data_mode: PluginDataMode::Delay,
            capabilities: PluginCapabilitiesWire {
                traded_volume: true,
                ..PluginCapabilitiesWire::default()
            },
        },
        PluginToHostMsg::TapeBackfill {
            symbol: "WINZ26".to_string(),
            trades: vec![sample_trade.clone()],
            complete: true,
        },
        PluginToHostMsg::Trade {
            symbol: "WINZ26".to_string(),
            trade: sample_trade.clone(),
        },
        PluginToHostMsg::TradesBatch {
            symbol: "WINZ26".to_string(),
            trades: vec![sample_trade.clone()],
        },
        PluginToHostMsg::BookSnapshot {
            symbol: "WINZ26".to_string(),
            timestamp_ms: 1_700_000_000_200,
            sequence: Some(10),
            bids: vec![sample_level.clone()],
            asks: vec![sample_level.clone()],
            coverage: None,
        },
        PluginToHostMsg::BookDelta {
            symbol: "WINZ26".to_string(),
            timestamp_ms: 1_700_000_000_250,
            sequence: Some(11),
            bids: vec![sample_level],
            asks: Vec::new(),
        },
        PluginToHostMsg::OhlcvHistory {
            request_id: 7,
            symbol: "WINZ26".to_string(),
            interval_ms: 60_000,
            candles: vec![sample_candle],
            is_last: true,
            incomplete: false,
        },
        PluginToHostMsg::HistoryPrepended {
            request_id: 8,
            symbol: "WINZ26".to_string(),
            trades: vec![sample_trade],
            exhausted: false,
            by_trade_id: false,
        },
        PluginToHostMsg::QuoteReference {
            symbol: "WINZ26".to_string(),
            timestamp_ms: 1_700_000_000_300,
            prev_close: Some(Decimal::new(131_000, 0)),
            open: Some(Decimal::new(131_100, 0)),
            high: Some(Decimal::new(131_400, 0)),
            low: Some(Decimal::new(130_900, 0)),
            last: Some(Decimal::new(131_250, 0)),
            tick_size: Some(Decimal::new(5, 0)),
            data_mode: PluginDataMode::Realtime,
            day_open: None,
            valid_from_ms: None,
            valid_until_ms: None,
        },
        PluginToHostMsg::DealCounter {
            symbol: "WINZ26".to_string(),
            timestamp_ms: 1_700_000_000_350,
            deals: 1234,
        },
        PluginToHostMsg::SymbolsList {
            request_id: 9,
            symbols: vec![PluginSymbolInfoWire {
                symbol: "WINZ26".to_string(),
                description: Some("Mini Ibovespa Future".to_string()),
                exchange: Some("B3".to_string()),
                tick_size: Some(Decimal::new(5, 0)),
            }],
            error: None,
        },
    ];

    for msg in messages {
        let json = serde_json::to_string(&msg).expect("serialize plugin msg");
        assert!(json.contains("\"type\":\""), "missing type tag in {json}");
        let decoded: PluginToHostMsg = serde_json::from_str(&json).expect("deserialize plugin msg");
        assert_eq!(decoded, msg);
    }
}

#[test]
fn manifest_description_and_quote_reference_optional_fields_default() {
    let minimal_toml = r#"
            schema = 1
            id = "cedro-b3"
            name = "Cedro B3"
            short_name = "CED"
            chip = "C"
            version = "0.1.0"
            capabilities = ["market_data"]
            command = ["quantick-plugin-cedro"]
        "#;
    let manifest: PluginManifest =
        toml::from_str(minimal_toml).expect("manifest without description parses");
    assert!(manifest.description.is_empty());
    assert!(manifest.asset_families.is_empty());
    assert!(manifest.validate().is_ok());

    let minimal_quote = r#"{"type":"quote_reference","symbol":"WINZ26"}"#;
    let decoded: PluginToHostMsg =
        serde_json::from_str(minimal_quote).expect("quote_reference with defaults parses");
    assert_eq!(
        decoded,
        PluginToHostMsg::QuoteReference {
            symbol: "WINZ26".to_string(),
            timestamp_ms: 0,
            prev_close: None,
            open: None,
            high: None,
            low: None,
            last: None,
            tick_size: None,
            data_mode: PluginDataMode::Unknown,
            day_open: None,
            valid_from_ms: None,
            valid_until_ms: None,
        }
    );
}

/// Lines the two market-data plugins really send.
#[test]
fn recorded_market_data_hellos_report_no_execution() {
    for (recorded, id) in [
        (
            include_str!("../tests/fixtures/cedro_hello.json"),
            "cedro-crystal",
        ),
        (
            include_str!("../tests/fixtures/metatrader_hello.json"),
            "metatrader5",
        ),
    ] {
        let PluginToHostMsg::Hello {
            plugin_id,
            capabilities,
            execution,
            ..
        } = serde_json::from_str(recorded).expect("a recorded hello parses")
        else {
            panic!("{id}: not a hello");
        };
        assert_eq!(plugin_id, id);
        assert!(capabilities.book_capture, "{id}");
        assert_eq!(execution, None, "{id}");
    }
}

#[test]
fn unknown_fields_are_ignored_and_unknown_types_are_refused() {
    let from_host = |line| serde_json::from_str::<HostToPluginMsg>(line);
    let from_plugin = |line| serde_json::from_str::<PluginToHostMsg>(line);
    assert_eq!(
        from_host(r#"{"type":"ping","seq":1,"later":true}"#).ok(),
        Some(HostToPluginMsg::Ping { seq: 1 })
    );
    assert_eq!(
        from_plugin(r#"{"type":"exec_link","up":true,"later":{"a":1}}"#).ok(),
        Some(PluginToHostMsg::ExecLink {
            up: true,
            sentence: None
        })
    );
    assert!(from_host(r#"{"type":"order_replace","id":"a"}"#).is_err());
    assert!(from_plugin(r#"{"type":"order_unheard_of"}"#).is_err());
}

#[test]
fn a_folder_of_scripts_has_no_command_and_no_other_capability() {
    use PluginCapabilityKind::{Execution, MarketData, Scripts};
    let program = ["run".to_string()];
    let cases: [(&str, &[PluginCapabilityKind], &[String], bool); 4] = [
        ("scripts alone", &[Scripts], &[], true),
        ("scripts with a command", &[Scripts], &program, false),
        ("scripts and a feed", &[Scripts, MarketData], &[], false),
        ("a program without one", &[Execution], &[], false),
    ];
    for (row, capabilities, command, valid) in cases {
        let mut manifest = sample_manifest();
        manifest.capabilities = capabilities.to_vec();
        manifest.command = command.to_vec();
        assert_eq!(manifest.validate().is_ok(), valid, "{row}");
    }
    let raw = toml::to_string(&sample_manifest()).expect("serializes");
    let silent: String = (raw.lines().filter(|line| !line.starts_with("command")))
        .map(|line| format!("{line}\n"))
        .collect();
    let parsed: PluginManifest = toml::from_str(&silent).expect("command may be left out");
    assert!(parsed.command.is_empty());
}

/// Serde skips a key it does not know, which is how an older quantick reads a
/// newer plugin; a message that sets none of the optional fields says none.
#[test]
fn an_optional_field_is_left_out_when_unset_and_skipped_when_unknown() {
    let line = r#"{"type":"tape_gap","symbol":"X","from_ms":1,"to_ms":2,"later":true}"#;
    let gap: PluginToHostMsg = serde_json::from_str(line).expect("unknown keys pass");
    assert_eq!(
        serde_json::to_string(&gap).expect("encodes"),
        r#"{"type":"tape_gap","symbol":"X","from_ms":1,"to_ms":2}"#
    );
}

/// A plugin answers for each feed it lists, and a `symbol_suffix` parts that
/// feed's symbols from its siblings'.
#[test]
fn a_suffix_keeps_each_symbol_on_its_own_feed() {
    let feed = |id: &str, symbol: &str, symbol_suffix: Option<&str>| PluginFeed {
        id: id.to_owned(),
        name: id.to_owned(),
        symbols: vec![symbol.to_owned()],
        symbol_suffix: symbol_suffix.map(str::to_owned),
        ..PluginFeed::default()
    };
    let mut manifest = sample_manifest();
    manifest.id = "pair".to_owned();
    manifest.feeds = vec![
        feed("pair", "BTCUSDT", None),
        feed("pair-futures", "BTCUSDT.p", Some(".p")),
    ];
    assert!(manifest.validate().is_ok());
    for (id, answers) in [("pair", true), ("pair-futures", true), ("other", false)] {
        assert_eq!(manifest.answers(id), answers, "{id}");
    }

    let takes = "symbols of upper-case letters and digits ending in '.p'";
    let sibling = "symbols without '.p', which another feed of the same venue takes";
    for (id, symbol, refused) in [
        ("pair", "BTCUSDT", None),
        ("pair", "BTCUSDT.p", Some(sibling)),
        ("pair", "BTCUSDT.P", Some(sibling)),
        ("unlisted", "BTCUSDT.p", Some(sibling)),
        ("pair-futures", "BTCUSDT.p", None),
        ("pair-futures", "BTCUSDT", Some(takes)),
        ("pair-futures", "btcusdt.p", Some(takes)),
        ("pair-futures", ".p", Some(takes)),
    ] {
        let said = manifest.refused_symbol(id, symbol);
        assert_eq!(said.as_deref(), refused, "{id} {symbol}");
    }

    manifest.feeds[0] = feed("pair", "BTCUSDT.p", None);
    let error = manifest.validate().expect_err("a symbol on the wrong feed");
    assert!(error.to_string().contains(sibling), "{error}");
}

/// A `quote_reference` without a window is written as before it existed, and
/// a field a reader does not know does not cost it the message.
#[test]
fn a_quote_reference_window_is_optional_both_ways() {
    let line = r#"{"type":"quote_reference","symbol":"WINZ26","valid_from_ms":10,"valid_until_ms":20,"a_later_field":1}"#;
    let mut decoded: PluginToHostMsg = serde_json::from_str(line).unwrap();
    let PluginToHostMsg::QuoteReference {
        valid_from_ms,
        valid_until_ms,
        ..
    } = &mut decoded
    else {
        panic!("{decoded:?}");
    };
    assert_eq!(
        (valid_from_ms.take(), valid_until_ms.take()),
        (Some(10), Some(20))
    );
    let written = serde_json::to_string(&decoded).unwrap();
    assert!(!written.contains("valid_"), "{written}");
}
