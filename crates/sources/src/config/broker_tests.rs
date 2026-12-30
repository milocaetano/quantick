use super::*;

#[test]
fn the_defaults_are_off_refuse_agents_and_validate() {
    let settings = BrokerSettings::default();
    assert!(!settings.metatrader.enabled);
    assert!(!settings.metatrader.allow_agent_orders);
    assert_eq!(settings.validate(&MetaTraderSettings::default()), Ok(()));
}

#[test]
fn impossible_settings_are_refused_with_the_key() {
    let feed = MetaTraderSettings::default();
    let with = |change: fn(&mut MetaTraderBrokerSettings)| {
        let mut settings = BrokerSettings::default();
        change(&mut settings.metatrader);
        settings.validate(&feed).unwrap_err().to_string()
    };
    assert!(with(|s| s.magic = 0).contains("magic"));
    assert!(with(|s| s.exec_port = 0).contains("exec_port"));
    assert!(with(|s| s.exec_port = 9100).contains("feed port"));
    assert!(with(|s| s.deviation_points = 99_999).contains("deviation_points"));
}

fn read(text: &str) -> BrokerSettings {
    toml::from_str(text).expect("the section parses")
}

#[test]
fn a_plugin_named_with_only_its_symbols_is_off_and_guarded() {
    let settings = read(r#"[plugins.example.symbols]"#);
    assert_eq!(settings.validate(&MetaTraderSettings::default()), Ok(()));
    let plugin = &settings.plugins["example"];
    assert_eq!(plugin, &PluginVenueSettings::default());
    assert!(!plugin.enabled);
    assert!(!plugin.allow_agent_orders);
    assert!(plugin.treat_as_real);
    assert!(!plugin.allow_real_account);
    assert_eq!(plugin.stop_limit_offset_ticks, 40);
    assert!(plugin.price_check);
    assert_eq!(plugin.max_price_gap_percent, Decimal::ONE);
}

#[test]
fn every_plugin_key_is_read_and_a_misspelt_one_refused() {
    let hash = "0123456789abcdefABCDEF".repeat(3)[..64].to_owned();
    let text = format!(
        r#"
        [plugins.example]
        enabled = true
        allow_agent_orders = true
        treat_as_real = false
        allow_real_account = true
        stop_limit_offset_ticks = 12
        price_check = false
        max_price_gap_percent = 0.5
        binary_sha256 = "{hash}"
        config = "desk/example.toml"
        symbols = {{ A = {{ symbol = "B", tick = "5" }} }}
        "#
    );
    let settings = read(&text);
    assert_eq!(settings.validate(&MetaTraderSettings::default()), Ok(()));
    let symbols = toml::from_str(r#"A = { symbol = "B", tick = "5" }"#).expect("the map parses");
    assert_eq!(
        settings.plugins["example"],
        PluginVenueSettings {
            enabled: true,
            allow_agent_orders: true,
            treat_as_real: false,
            allow_real_account: true,
            stop_limit_offset_ticks: 12,
            price_check: false,
            max_price_gap_percent: Decimal::new(5, 1),
            binary_sha256: Some(hash),
            config: Some("desk/example.toml".into()),
            symbols,
        }
    );
    let misspelt = text.replace("treat_as_real", "treat_as_reel");
    assert!(toml::from_str::<BrokerSettings>(&misspelt).is_err());
}

#[test]
fn an_impossible_plugin_grant_is_refused_with_the_key() {
    let not_hex = format!("binary_sha256 = '{}'", "g".repeat(64));
    let cases = [
        ("enabled = true", "symbols is empty"),
        (
            "symbols.'' = { symbol = 'B', tick = '1' }",
            "chart symbol ''",
        ),
        (
            "symbols.A = { symbol = '', tick = '1' }",
            "execution symbol ''",
        ),
        (
            "symbols.A = { symbol = 'B ', tick = '1' }",
            "execution symbol 'B '",
        ),
        ("symbols.A = { symbol = 'B', tick = '0' }", "symbols.A.tick"),
        (
            "symbols.A = { symbol = 'B', tick = '-5' }",
            "symbols.A.tick",
        ),
        ("stop_limit_offset_ticks = 0", "stop_limit_offset_ticks"),
        ("stop_limit_offset_ticks = 1001", "stop_limit_offset_ticks"),
        ("max_price_gap_percent = 0.0", "max_price_gap_percent"),
        ("max_price_gap_percent = 10.1", "max_price_gap_percent"),
        ("binary_sha256 = 'abc'", "binary_sha256"),
        (not_hex.as_str(), "binary_sha256"),
    ];
    for (line, named) in cases {
        let settings = read(&format!("[plugins.x]\n{line}"));
        let refused = settings.validate(&MetaTraderSettings::default());
        let error = refused.expect_err(line).to_string();
        assert!(error.contains("broker.plugins.x."), "{line}: {error}");
        assert!(error.contains(named), "{line}: {error}");
    }
}

#[test]
fn metatrader_and_one_plugin_may_be_granted_and_two_plugins_are_refused() {
    let on = |id: &str| {
        format!("[plugins.{id}]\nenabled = true\nsymbols.A = {{ symbol = \"B\", tick = \"1\" }}\n")
    };
    let metatrader = "[metatrader]\nenabled = true\n";
    let plugin = |id: &str| Some(VenueGrant::Plugin(id.to_owned()));
    let cases = [
        ("none", String::new(), None, None),
        ("one plugin", on("one"), plugin("one"), None),
        (
            "one plugin beside one that is off",
            on("one") + "[plugins.two]\n",
            plugin("one"),
            None,
        ),
        (
            "MetaTrader and a plugin, MetaTrader chosen at launch",
            metatrader.to_owned() + &on("one"),
            Some(VenueGrant::MetaTrader),
            None,
        ),
        (
            "two plugins",
            on("one") + &on("two"),
            plugin("one"),
            Some(["broker.plugins.one.enabled", "broker.plugins.two.enabled"]),
        ),
    ];
    for (row, text, granted, refused) in cases {
        let settings = read(&text);
        assert_eq!(settings.launch_venue(), granted, "{row}");
        let verdict = settings.validate(&MetaTraderSettings::default());
        match refused {
            None => assert_eq!(verdict, Ok(()), "{row}"),
            Some(keys) => {
                let error = verdict.expect_err(row).to_string();
                for key in keys {
                    assert!(error.contains(key), "{row}: {error}");
                }
            }
        }
    }
}
