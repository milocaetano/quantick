//! The tab core's selection decisions and the market facts it declares,
//! against a two-feed config.

use std::path::Path;

use quantick_sources::config::ProviderKind;
use quantick_stores::config::{AppConfig, ConfigSource, EMBEDDED_DEFAULT, FeedConfig};
use quantick_stores::script_alarms::SourceRef;
use quantick_strategy::{ArmedState, DisarmReason};
use quantick_trading::{Commission, FillCosts};
use rust_decimal::Decimal;

use crate::live_sync::LiveSync;
use crate::strategies_tests::{DrawingId, instance};
use crate::tab_core::{DEFAULT_HISTORY_STEP, Selection, TabCore};

/// `alpha` (`AAA`, `BBB`) on Binance and `beta` (`CCC`) on Hyperliquid.
pub(crate) fn config() -> AppConfig {
    let missing = Path::new("no-added-symbols.toml");
    let mut config = quantick_stores::config::parse_config_source(
        EMBEDDED_DEFAULT,
        &ConfigSource::Embedded,
        missing,
    )
    .expect("the embedded default parses");
    config.feeds = vec![
        FeedConfig::new("alpha", "Alpha", ProviderKind::Binance, &["AAA", "BBB"]),
        FeedConfig::new("beta", "Beta", ProviderKind::Hyperliquid, &["CCC"]),
    ];
    config
}

fn core() -> TabCore<DrawingId> {
    TabCore::new("alpha".to_owned(), "AAA".to_owned())
}

#[test]
fn a_new_core_streams_what_it_shows() {
    let core = core();
    assert_eq!(core.active, ("alpha".to_owned(), "AAA".to_owned()));
    assert_eq!(core.history_step, DEFAULT_HISTORY_STEP);
    assert_eq!(core.history_trades, 0);
    assert_eq!(core.chip_label(), "", "no label before the config is read");
}

#[test]
fn the_chip_label_names_symbol_and_venue_and_follows_a_refresh() {
    let config = config();
    let mut core = core();
    core.refresh_chip_label(&config);
    assert_eq!(core.chip_label(), "AAA · Alpha");
    core.select("beta", "CCC");
    assert_eq!(core.chip_label(), "AAA · Alpha", "only a refresh relabels");
    core.refresh_chip_label(&config);
    assert_eq!(core.chip_label(), "CCC · Beta");
    assert_eq!(core.feed_display_name(&config), "Beta");
}

#[test]
fn an_unoffered_symbol_falls_back_to_the_feeds_first() {
    let config = config();
    let mut core = core();
    core.select("beta", "AAA");
    core.ensure_symbol_valid(&config);
    assert_eq!(core.symbol, "CCC");
}

#[test]
fn settle_source_changes_nothing_while_replaying() {
    let config = config();
    let mut core = core();
    core.select("beta", "WINJ26");
    core.settle_source(&config, true);
    assert_eq!(core.symbol, "WINJ26", "the recorded symbol stays");
    assert_eq!(core.chip_label(), "");
    core.settle_source(&config, false);
    assert_eq!(core.symbol, "CCC");
    assert_eq!(core.chip_label(), "CCC · Beta");
}

#[test]
fn settle_selection_decides_unchanged_snap_back_or_switch() {
    let config = config();
    // (row, selection, replaying, expected decision, selection after)
    let rows = [
        (
            "same",
            ("alpha", "AAA"),
            false,
            Selection::Unchanged,
            ("alpha", "AAA"),
        ),
        (
            "replay",
            ("beta", "CCC"),
            true,
            Selection::Unchanged,
            ("beta", "CCC"),
        ),
        (
            "missing",
            ("gone", "ZZZ"),
            false,
            Selection::SnappedBack,
            ("alpha", "AAA"),
        ),
        (
            "switch",
            ("beta", "CCC"),
            false,
            Selection::Switch(ProviderKind::Hyperliquid),
            ("beta", "CCC"),
        ),
    ];
    for (row, (feed, symbol), replaying, expected, after) in rows {
        let mut core = core();
        core.select(feed, symbol);
        assert_eq!(core.settle_selection(&config, replaying), expected, "{row}");
        assert_eq!(
            (core.feed_id.as_str(), core.symbol.as_str()),
            after,
            "{row}"
        );
        assert_eq!(core.active, ("alpha".to_owned(), "AAA".to_owned()), "{row}");
    }
}

#[test]
fn commit_switch_disarms_forgets_the_backfill_and_relabels() {
    let config = config();
    let mut core = core();
    core.market
        .strategies
        .pane_mut(7)
        .anchors
        .arm(instance(DrawingId(1)));
    core.history_trades = 42;
    core.select("beta", "CCC");
    core.commit_switch(&config);
    let pane = core.market.strategies.pane(7).expect("the pane");
    assert_eq!(
        pane.anchors.instances[0].armed.state(),
        &ArmedState::Disarmed {
            reason: DisarmReason::MarketChanged
        }
    );
    assert_eq!(core.history_trades, 0);
    assert_eq!(core.active, ("beta".to_owned(), "CCC".to_owned()));
    assert_eq!(core.chip_label(), "CCC · Beta");
}

#[test]
fn the_alert_source_names_the_replay_or_the_live_feed() {
    let active = ("alpha".to_owned(), "AAA".to_owned());
    let path = Path::new("WINJ26.csv");
    assert!(matches!(
        TabCore::<DrawingId>::alert_source(&active, None),
        SourceRef::Live("alpha")
    ));
    assert!(matches!(
        TabCore::<DrawingId>::alert_source(&active, Some(path)),
        SourceRef::Replay(replay) if replay == path
    ));
}

/// What the paper follows for `core`'s selected market, on a config where
/// `alpha`'s `BBB` declares a half-point tick and priced fills.
fn declared_on_priced_config(core: &TabCore<DrawingId>) -> LiveSync {
    let mut config = config();
    let alpha = &mut config.feeds[0];
    let widgets = serde_json::json!({ "tick": "0.5" });
    let costs = serde_json::json!({ "commission": "0.25", "slippage_ticks": 1 });
    (alpha.symbol_widgets).insert("BBB".to_owned(), serde_json::from_value(widgets).unwrap());
    (alpha.symbol_costs).insert("BBB".to_owned(), serde_json::from_value(costs).unwrap());
    core.declared_sync(&config)
}

#[test]
fn declared_sync_reads_tick_and_costs_of_the_selected_market() {
    let mut core = core();
    core.select("alpha", "BBB");
    let tick = Decimal::new(5, 1);
    let costs = FillCosts::new(
        Commission::PerContract(Decimal::new(25, 2)),
        1,
        Some(tick),
        false,
    );
    let costs = costs.expect("valid costs");
    assert_eq!(
        declared_on_priced_config(&core),
        LiveSync::Declared {
            tick: Some(tick),
            costs
        },
        "the selection's market, not the one still streaming"
    );
    core.select("alpha", "AAA");
    assert_eq!(
        declared_on_priced_config(&core),
        LiveSync::Declared {
            tick: None,
            costs: FillCosts::default()
        },
        "a sibling symbol declares nothing of BBB's"
    );
}

#[test]
fn a_feed_missing_from_config_declares_no_tick_and_default_costs() {
    let mut core = core();
    core.select("gone", "BBB");
    assert_eq!(
        declared_on_priced_config(&core),
        LiveSync::Declared {
            tick: None,
            costs: FillCosts::default()
        }
    );
}
