//! A dead data plugin is reconnected without a hand, and only where a hand's
//! own press could not block a login.

use quantick_engine::Trade;
use quantick_sources::config::MetaTraderSettings;
use quantick_sources::feed_event::{FeedEvent, FeedNotice};
use quantick_stores::config::{AppConfig, FeedConfig};

use crate::feed_state::{PLUGIN_GAVE_UP_HEADLINE, PLUGIN_RETRY_HEADLINE};
use crate::tab::test_support::{FakePort, TestTab, tab_on, test_config, trade};

/// The one feed no plugin serves.
fn built_in_config() -> AppConfig {
    let feed = FeedConfig::new("metatrader", "MetaTrader", "metatrader", &["TESTUSDT"]);
    AppConfig::with_feeds("metatrader", "TESTUSDT", vec![feed])
}

fn tab() -> TestTab {
    tab_on(&test_config(), "binance", "TESTUSDT")
}

fn print(tab: &mut TestTab, print: Trade) {
    // Twice: a resumed session's first print closes its seam and is not
    // counted as live.
    tab.port.events.push_back(FeedEvent::Live(print.clone()));
    tab.port.events.push_back(FeedEvent::Live(print));
    tab.drain_feed(0);
}

fn die(tab: &mut TestTab) {
    tab.port.events_closed = true;
    tab.drain_feed(0);
}

/// One frame's look at `now_ms`: whether a new session was started.
fn frame(tab: &mut TestTab, config: &AppConfig, now_ms: i64) -> bool {
    let mut pressed = false;
    let mut spawn = |_: &FeedConfig, _: &str, _: &MetaTraderSettings, _| {
        pressed = true;
        FakePort::default()
    };
    tab.reconnect_dead_plugin(config, now_ms, &mut spawn);
    pressed
}

fn headline(tab: &TestTab) -> &str {
    match &tab.link.notice {
        FeedNotice::Reconnecting { headline } | FeedNotice::Attention { headline, .. } => headline,
        _ => "",
    }
}

#[test]
fn a_plugin_that_dies_once_comes_back_and_the_gap_is_marked() {
    let (config, mut tab) = (test_config(), tab());
    print(&mut tab, trade(1));
    die(&mut tab);
    assert!(!frame(&mut tab, &config, 0), "one second first");
    assert_eq!(headline(&tab), PLUGIN_RETRY_HEADLINE);
    assert!(!frame(&mut tab, &config, 999));
    assert!(frame(&mut tab, &config, 1_000));

    let late = Trade {
        timestamp_ms: 900_000,
        ..trade(5_000)
    };
    print(&mut tab, late);
    assert_eq!(tab.link.seams.gaps().len(), 1, "the silence is marked");
}

#[test]
fn a_plugin_that_dies_for_good_is_tried_twice_and_left() {
    let (config, mut tab) = (test_config(), tab());
    print(&mut tab, trade(1));
    die(&mut tab);
    frame(&mut tab, &config, 0);
    assert!(frame(&mut tab, &config, 1_000));
    die(&mut tab);
    assert!(!frame(&mut tab, &config, 1_000));
    assert!(!frame(&mut tab, &config, 2_999), "two seconds now");
    assert!(frame(&mut tab, &config, 3_000));
    die(&mut tab);
    assert!(!frame(&mut tab, &config, 3_000));
    assert_eq!(headline(&tab), PLUGIN_GAVE_UP_HEADLINE);
    assert!(!frame(&mut tab, &config, 600_000));
}

/// Each run delivers and dies at once: the waits walk on, then stop.
#[test]
fn a_plugin_that_keeps_crashing_is_left_after_five_tries() {
    let (config, mut tab) = (test_config(), tab());
    let mut now = 0;
    for (run, delay) in [1_000, 2_000, 5_000, 15_000, 30_000]
        .into_iter()
        .enumerate()
    {
        print(&mut tab, trade(run as u64 + 1));
        die(&mut tab);
        assert!(!frame(&mut tab, &config, now));
        assert!(!frame(&mut tab, &config, now + delay - 1));
        now += delay;
        assert!(frame(&mut tab, &config, now), "try {run}");
    }
    print(&mut tab, trade(9));
    die(&mut tab);
    frame(&mut tab, &config, now);
    assert_eq!(headline(&tab), PLUGIN_GAVE_UP_HEADLINE);
}

#[test]
fn a_plugin_that_never_delivered_or_asked_for_attention_is_not_tried() {
    let config = test_config();
    let mut silent = tab();
    die(&mut silent);
    frame(&mut silent, &config, 0);
    assert!(!frame(&mut silent, &config, 60_000));

    let mut asked = tab();
    print(&mut asked, trade(1));
    let attention = FeedNotice::attention("log in", "open the plugin");
    asked.port.notices.push_back(attention);
    // The plugin's own farewell follows it and takes the card.
    let headline = "disconnected".to_owned();
    let farewell = FeedNotice::Reconnecting { headline };
    asked.port.notices.push_back(farewell);
    asked.drain_notices();
    die(&mut asked);
    frame(&mut asked, &config, 0);
    assert!(!frame(&mut asked, &config, 60_000));
}

#[test]
fn two_tabs_of_one_plugin_start_at_the_same_moment_and_a_built_in_feed_never() {
    let config = test_config();
    let (mut first, mut second) = (tab(), tab());
    for tab in [&mut first, &mut second] {
        print(tab, trade(1));
        die(tab);
        assert!(!frame(tab, &config, 0));
    }
    assert!(frame(&mut first, &config, 1_000));
    assert!(frame(&mut second, &config, 1_000));

    let mut built_in = tab_on(&built_in_config(), "metatrader", "TESTUSDT");
    print(&mut built_in, trade(1));
    die(&mut built_in);
    frame(&mut built_in, &built_in_config(), 0);
    assert!(!frame(&mut built_in, &built_in_config(), 60_000));
}
