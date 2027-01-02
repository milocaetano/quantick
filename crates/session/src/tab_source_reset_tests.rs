//! What a tab forgets when its source resets, reconnects or switches market,
//! and how a split's venue prefix meets the bars the tape built.

use quantick_sources::config::starting_capabilities;
use std::sync::Arc;

use quantick_chart::loading::LoadingTask;
use quantick_chart::style::ChartStyle;
use quantick_chart_interaction::pane::PaneSide;
use quantick_drawings::{ChartPoint, DrawingTool};
use quantick_engine::bar_registry::definitions::{DOLLAR, IMBALANCE, TICK, TIME, VOLUME};
use quantick_paper::instruments::InstrumentCatalog;
use quantick_paper::pnl::PnlSettings;
use quantick_sources::config::{BackfillState, FeedCapabilities, MetaTraderSettings, TapeBackfill};
use quantick_sources::feed_event::{FeedEvent, FeedGap};
use quantick_sources::link_request::LinkRequest;
use quantick_sources::ohlcv::{OHLCV_BASE_INTERVAL_MS, OhlcvSlice};
use quantick_sources::seams::ResumeSeam;
use quantick_workspace::canvas_layout::{CanvasLayout, PaneIdAllocator};
use rust_decimal::Decimal;

use crate::HistoryPolicy;
use crate::tab::test_support::{FakePort, TestTab, tab, test_config, trade};

/// Finding: a Reconnect pressed while the old feed was refilling left
/// `feed.status` reading `filling` for good — the feed that would have
/// finished the report was gone with its channel.
#[test]
fn a_reconnect_mid_refill_drops_the_report_nobody_will_finish() {
    let mut tab = tab();
    let filling = TapeBackfill {
        from_ms: 1_100,
        to_ms: 90_000,
        state: BackfillState::Filling,
        received: 10,
    };
    tab.port
        .events
        .push_back(FeedEvent::LiveBatch(vec![trade(1)]));
    tab.port.events.push_back(FeedEvent::RefillStatus(filling));
    tab.drain_feed(0);
    assert_eq!(tab.link.feed_integrity.last_refill, Some(filling));

    // Respawned onto a fresh feed, as the Reconnect button does.
    let mut handle = Some(FakePort {
        capabilities: Some(starting_capabilities("metatrader")),
        ..FakePort::default()
    });
    let mut spawn = |_: &quantick_stores::config::FeedConfig,
                     _: &str,
                     _: &MetaTraderSettings,
                     _| handle.take().expect("spawned once");
    assert!(tab.reconnect_feed_with_spawn(&test_config(), &mut spawn));
    assert_eq!(
        tab.link.feed_integrity.last_refill, None,
        "the new feed refills from the chart's seam and reports for itself"
    );
}

/// Older pages still waiting to be put on the chart are the chart's already:
/// the new feed pages from the oldest of them, or it sends them twice.
#[test]
fn a_reconnect_pages_from_the_oldest_page_still_waiting() {
    let mut tab = tab();
    let backfill = FeedEvent::Backfilled((101..=110).map(trade).collect());
    tab.port.events.push_back(backfill);
    tab.drain_feed(0);
    for page in [91..=100, 81..=90] {
        let page = Arc::new(page.map(trade).collect());
        assert!(tab.flow_pane.receive_history(page, true), "the page waits");
    }

    let mut spawn = |_: &quantick_stores::config::FeedConfig,
                     _: &str,
                     _: &MetaTraderSettings,
                     _| FakePort::default();
    assert!(tab.reconnect_feed_with_spawn(&test_config(), &mut spawn));
    let sent = tab.port.requests.iter().find_map(|request| match request {
        LinkRequest::ResumeAfter(seam) => Some(*seam),
        _ => None,
    });
    let expected = ResumeSeam {
        last_ms: trade(110).timestamp_ms,
        held_at_last: 1,
        last_id: Some(110),
        oldest_ms: trade(81).timestamp_ms,
        oldest_id: Some(81),
    };
    assert_eq!(sent, Some(expected));
}

#[test]
fn a_source_reset_restarts_the_history_wait() {
    // The admitted older request is abandoned; the reset starts one refill.
    let mut tab = tab();
    let backfill = FeedEvent::Backfilled((1..=10).map(trade).collect());
    tab.port.events.push_back(backfill);
    tab.drain_feed(0);
    let _ = tab.request_older_history(&test_config());
    assert_eq!(tab.loading.count(LoadingTask::History), 1);
    let line = DrawingTool::by_id("horizontal-line").expect("a registered tool");
    tab.flow_pane
        .drawings
        .place(line, ChartPoint::at_time(1.0, 100.0, None));

    tab.port.events.push_back(FeedEvent::Reset);
    tab.drain_feed(0);
    assert_eq!(tab.loading.count(LoadingTask::History), 1);
    assert_eq!(
        tab.flow_pane.drawings.items().len(),
        1,
        "a rewind rebuilds the bars, not the trader's marks"
    );
}

/// A floor and a seam both belong to the timeline that made them. Carried
/// into another market they filter its prints against the old clock and
/// paint a gap on a chart that never reconnected.
#[test]
fn a_market_switch_leaves_no_floor_and_no_seam_behind() {
    let mut tab = tab();
    tab.port
        .events
        .push_back(FeedEvent::LiveBatch(vec![trade(1)]));
    tab.drain_feed(0);
    let floor = tab.link.latest_trade_ms;
    tab.link.seams.arm(floor);
    tab.link.seams.retain(
        FeedGap {
            from_ms: 1,
            to_ms: 1_000_000,
        },
        "",
        "",
    );

    tab.reset_market_state();
    assert_eq!(tab.link.seams.floor(), None);
    assert!(tab.link.seams.gaps().is_empty());
}

/// A minute candle at `minute`, priced so a fold is visible in the result.
fn venue_candle(minute: i64, seed: i64) -> quantick_engine::Bar {
    let open_time = minute * OHLCV_BASE_INTERVAL_MS;
    quantick_engine::Bar {
        open_time,
        close_time: open_time + OHLCV_BASE_INTERVAL_MS - 1,
        open: Decimal::from(100 + seed),
        high: Decimal::from(110 + seed),
        low: Decimal::from(90 + seed),
        close: Decimal::from(105 + seed),
        buy_volume: Decimal::from(2),
        sell_volume: Decimal::from(3),
        trade_count: 7,
    }
}

/// Venue candles for the minutes *before* the fixture trades, which start
/// in minute 0 — so the prefix never overlaps the engine's own bars.
fn venue_history(count: i64) -> Vec<quantick_engine::Bar> {
    (-count..0)
        .map(|m| venue_candle(m, m.rem_euclid(5)))
        .collect()
}

/// One print a second into `minute`.
fn minute_trade(minute: i64) -> quantick_engine::Trade {
    let mut print = trade(minute.unsigned_abs() + 1);
    print.timestamp_ms = minute * OHLCV_BASE_INTERVAL_MS + 1_000;
    print
}

/// A split tab whose feed reports candle history: two hundred one-minute
/// prints on tick bars beside a minute chart, drained as the window's
/// frames drain it.
fn history_tab() -> TestTab {
    let mut tab = tab();
    tab.attach_for_test(FakePort {
        capabilities: Some(FeedCapabilities {
            transport: true,
            history_paging: true,
            traded_volume: true,
            ohlcv_history: true,
            ..FeedCapabilities::none()
        }),
        ..FakePort::default()
    });
    tab.flow_pane.spec.retain(TICK.of(1));
    tab.apply_spec_changes();
    let trades = (0..200).map(minute_trade).collect();
    tab.port.events.push_back(FeedEvent::Backfilled(trades));
    frame(&mut tab);
    tab.set_layout(CanvasLayout::TimeAndFlow);
    let style = ChartStyle::default();
    tab.apply_pending_layout(0, &test_config(), &style, &mut PaneIdAllocator::new());
    frame(&mut tab);
    frame(&mut tab);
    tab
}

/// One frame's drain of the active tab, on the window's default history
/// settings: progressive candles, no venue lead-in under a tick chart.
fn frame(tab: &mut TestTab) {
    let policy = HistoryPolicy {
        progressive: true,
        venue_lead_in: false,
        frame: Default::default(),
    };
    tab.drain_frame(0, &test_config(), policy);
}

/// The venue's whole answer for the minutes in `bars`.
fn candle_reply(bars: Vec<quantick_engine::Bar>) -> FeedEvent {
    FeedEvent::OhlcvHistory {
        interval_ms: OHLCV_BASE_INTERVAL_MS,
        bars,
        slice: OhlcvSlice::Last { complete: true },
    }
}

/// (i) The venue prefix is counted apart from the bars built from prints,
/// in the order the chart puts them in.
#[test]
fn the_venue_prefix_is_counted_apart_from_the_built_bars() {
    let mut tab = history_tab();
    let venue_bars = |tab: &TestTab, side| tab.pane(side).series.history_prefix.len();
    assert_eq!(
        venue_bars(&tab, PaneSide::Time(0)),
        0,
        "nothing to disclose before the reply"
    );

    tab.port.events.push_back(candle_reply(venue_history(120)));
    frame(&mut tab);

    assert_eq!(venue_bars(&tab, PaneSide::Time(0)), 120);
    let time = tab.pane(PaneSide::Time(0));
    assert!(
        time.series
            .state
            .backfill_boundary()
            .is_some_and(|built| built > 0),
        "and the trade-derived counts are still their own"
    );
    // The flow pane beside it has no prefix and says nothing about one.
    assert_eq!(venue_bars(&tab, PaneSide::Flow), 0);
}

/// (j) A venue bucket covering the same window as the first engine bar
/// would sit after it in time and before it in slot order. It is dropped,
/// which is what keeps the composed series searchable.
#[test]
fn the_seam_drops_a_venue_bucket_that_overlaps_the_first_engine_bar() {
    let mut tab = history_tab();
    let first_open = |tab: &TestTab| {
        let state = &tab.pane(PaneSide::Time(0)).series.state;
        (state.bars().first().or_else(|| state.partial()))
            .map(|bar| bar.open_time)
            .expect("the pane holds the fixture trades")
    };
    let first_engine_open = first_open(&tab);

    // Two candles before the engine's first bar and one covering it.
    let mut bars = venue_history(2);
    bars.push(venue_candle(first_engine_open / OHLCV_BASE_INTERVAL_MS, 0));
    tab.port.events.push_back(candle_reply(bars));
    frame(&mut tab);

    let pane = tab.pane(PaneSide::Time(0));
    assert_eq!(
        pane.seam_slot(),
        2,
        "the overlapping bucket is dropped, which keeps the slot search sound"
    );
    // Dropping it is right for ordering and lossy for volume: the engine
    // bar inheriting that slot opened on its first print, part-way into
    // the interval the venue candle covered whole. The pane owns up to it
    // so a profile folding the slot can say so — the alternative is a
    // total that silently omits everything traded before the app
    // connected (36% of a minute, 94% of an hour, measured live).
    let first_open = first_open(&tab);
    assert_ne!(
        quantick_sources::candles::bucket_start(first_open, OHLCV_BASE_INTERVAL_MS),
        first_open,
        "the fixture's first engine bar opens inside its bucket"
    );
    let pane = tab.pane(PaneSide::Time(0));
    assert_eq!(
        pane.partial_bucket_slot(),
        Some(2),
        "the tape's first bar is named as partly covered"
    );
    // The composed series is non-decreasing in open_time, which is what
    // the slot search depends on.
    let opens: Vec<i64> = (0..pane.closed_slots())
        .filter_map(|slot| pane.slot_open_time(slot))
        .collect();
    assert!(
        opens.windows(2).all(|pair| pair[0] <= pair[1]),
        "open_time never decreases across the seam"
    );
}

/// "Load older" moves the first engine bar backwards in time, and the
/// prefix was trimmed against where that bar used to be.
///
/// Three clicks reach this on Binance: split the canvas, let the venue
/// history land, pull older trades. The venue candles covering the newly
/// re-cut minutes then sat in front of engine bars covering the *same*
/// minutes — the window drawn twice, `open_time` going backwards across
/// the seam, and the precondition `slot_at_time` documents quietly false.
#[test]
fn pulling_older_trades_re_trims_the_venue_prefix() {
    let mut tab = history_tab();
    tab.port.events.push_back(candle_reply(venue_history(120)));
    frame(&mut tab);
    assert_eq!(tab.pane(PaneSide::Time(0)).seam_slot(), 120);

    // Something anchored to a bar index, and a view off the live edge, so
    // the shift has something to preserve.
    let line = DrawingTool::by_id("horizontal-line").expect("a registered tool");
    let pane = tab.pane_mut(PaneSide::Time(0));
    let point = ChartPoint::at_time(150.0, 100.0, pane.slot_open_time(150));
    pane.drawings.place(line, point);
    let slots = pane.slots();
    pane.model.viewport.pan_pixels(40.0, slots);
    let edge_before = tab.pane(PaneSide::Time(0)).right_edge_time();
    let mark_before = tab.pane(PaneSide::Time(0)).drawings.items()[0].points[0];
    let mark_time_before = tab
        .pane(PaneSide::Time(0))
        .slot_open_time(mark_before.bar as usize);
    assert!(edge_before.is_some(), "the view is off the live edge");

    // Five minutes of older trades, inside the window the prefix covers.
    let older = (-5..0).map(minute_trade).collect();
    tab.port
        .events
        .push_back(FeedEvent::HistoryPrepended(older));
    frame(&mut tab);

    let pane = tab.pane(PaneSide::Time(0));
    let first_engine = pane
        .series
        .state
        .bars()
        .first()
        .or_else(|| pane.series.state.partial())
        .expect("the pane holds bars")
        .open_time;
    assert!(
        pane.series.history_prefix.iter().all(|bar| bar.open_time
            < quantick_sources::candles::bucket_start(first_engine, OHLCV_BASE_INTERVAL_MS)),
        "no venue candle may cover a minute the engine has now re-cut"
    );
    assert_eq!(
        pane.seam_slot(),
        115,
        "the five overlapping buckets left the prefix"
    );
    let opens: Vec<i64> = (0..pane.closed_slots())
        .filter_map(|slot| pane.slot_open_time(slot))
        .collect();
    assert!(
        opens.windows(2).all(|pair| pair[0] <= pair[1]),
        "and open_time still never decreases across the seam"
    );

    // The user was reading a market moment; they still are, and their mark
    // is still on the bar they put it on.
    assert_eq!(
        pane.right_edge_time(),
        edge_before,
        "the view kept the market time it was showing"
    );
    assert_eq!(
        pane.slot_open_time(pane.drawings.items()[0].points[0].bar as usize),
        mark_time_before,
        "and the mark kept the bar it was drawn against"
    );
}

/// The wall clock a refill test's drains are told.
const REFILL_NOW_MS: i64 = 90_000;

fn prints(ids: std::ops::RangeInclusive<u64>) -> Vec<quantick_engine::Trade> {
    ids.map(trade).collect()
}

fn drain_at_refill_now(tab: &mut TestTab) {
    tab.core.now.wall_ms = REFILL_NOW_MS;
    tab.drain_feed(0);
}

/// Respawn the tab onto a fresh feed, as the Reconnect button does.
fn reconnect_onto_fresh_feed(tab: &mut TestTab) {
    let mut handle = Some(FakePort {
        capabilities: Some(starting_capabilities("metatrader")),
        ..FakePort::default()
    });
    let mut spawn = |_: &quantick_stores::config::FeedConfig,
                     _: &str,
                     _: &MetaTraderSettings,
                     _| handle.take().expect("spawned once");
    assert!(tab.reconnect_feed_with_spawn(&test_config(), &mut spawn));
}

/// A refill moves the tape's newest print past the hole. Left where the
/// chart stopped, it made the stall readout call the feed silent for the
/// length of the hole and offer Reload before any live print, and a second
/// Reconnect resumed from before the hole.
#[test]
fn a_refill_moves_the_tape_to_its_last_print() {
    let mut tab = tab();
    tab.port
        .events
        .push_back(FeedEvent::LiveBatch(prints(1..=100)));
    drain_at_refill_now(&mut tab);

    reconnect_onto_fresh_feed(&mut tab);
    tab.port
        .events
        .push_back(FeedEvent::Refilled(prints(101..=200)));
    drain_at_refill_now(&mut tab);

    let last_ms = trade(200).timestamp_ms;
    assert_eq!(tab.link.latest_trade_ms, Some(last_ms));
    assert_eq!(tab.tape_age_at(last_ms + 1_000), Some(1_000));

    reconnect_onto_fresh_feed(&mut tab);
    assert_eq!(
        tab.link.seams.floor(),
        Some(last_ms),
        "the next reconnect resumes after the refilled prints"
    );
}

/// Refilled prints reach the order-flow layer. When they did not, FLOW was
/// blank across a refilled hole while one continuous load of the same tape
/// drew it.
#[test]
fn the_flow_layer_across_a_refilled_hole_matches_a_continuous_load() {
    let whole = prints(1..=300);
    let flow = |tab: &mut TestTab| {
        let tape = tab.tape_mut();
        tape.flush_for_test();
        let health = tape.health();
        (health.aggression_count, health.tape_age)
    };
    let bars = |tab: &TestTab| tab.flow_pane.series.state.bars().to_vec();

    let mut continuous = tab();
    continuous
        .port
        .events
        .push_back(FeedEvent::LiveBatch(whole.clone()));
    drain_at_refill_now(&mut continuous);

    let mut refilled = tab();
    refilled
        .port
        .events
        .push_back(FeedEvent::LiveBatch(whole[..100].to_vec()));
    drain_at_refill_now(&mut refilled);
    reconnect_onto_fresh_feed(&mut refilled);
    let events = &mut refilled.port.events;
    events.push_back(FeedEvent::Refilled(whole[100..250].to_vec()));
    events.push_back(FeedEvent::LiveBatch(whole[250..].to_vec()));
    drain_at_refill_now(&mut refilled);

    let expected = flow(&mut continuous);
    assert!(expected.0 > 0, "the test chart draws the FLOW layer");
    assert_eq!(flow(&mut refilled), expected, "FLOW across the hole");
    assert_eq!(bars(&refilled), bars(&continuous), "the bars too");
}

/// Opening pages, the trades read by id behind them and the live tape cut the
/// same bars as the same trades all heard live, under every rule.
#[test]
fn an_opening_cuts_the_bars_the_live_tape_cuts() {
    let whole = prints(1..=9_300);
    for spec in [
        TICK.of(50),
        TIME.of(60_000),
        VOLUME.of(Decimal::from(37)),
        DOLLAR.of(Decimal::from(5_000)),
        IMBALANCE.of(50),
    ] {
        let cut = |events: Vec<FeedEvent>| {
            let mut tab = tab();
            tab.flow_pane.set_spec(spec);
            tab.flow_pane.reset_series();
            tab.port.events.extend(events);
            drain_at_refill_now(&mut tab);
            let state = &tab.flow_pane.series.state;
            assert_eq!(state.trades().len(), whole.len(), "{spec:?}");
            (state.bars().to_vec(), state.partial().cloned())
        };
        let live = cut(vec![FeedEvent::LiveBatch(whole.clone())]);
        assert!(!live.0.is_empty(), "{spec:?} cuts bars");
        let opened = cut(vec![
            FeedEvent::Backfilled(whole[..9_000].to_vec()),
            FeedEvent::Refilled(whole[9_000..9_020].to_vec()),
            FeedEvent::LiveBatch(whole[9_020..].to_vec()),
        ]);
        assert_eq!(opened, live, "{spec:?}");
    }
}

/// The decimals belong to the market, said or seen: a feed respawned on the
/// same one keeps them, another symbol, venue or a recording's end starts them over.
#[test]
fn the_decimals_last_as_long_as_the_market() {
    use quantick_paper::report::SessionSource;
    type Replace = fn(&mut TestTab);
    let rows: [(&str, Replace, u32); 5] = [
        ("reconnect", reconnect_onto_fresh_feed, 1),
        (
            "reload",
            |tab| {
                let mut spawn = |_: &quantick_stores::config::FeedConfig,
                                 _: &str,
                                 _: &MetaTraderSettings,
                                 _| FakePort::default();
                assert!(tab.reload_feed_with_spawn(&test_config(), &mut spawn));
            },
            1,
        ),
        (
            "another symbol",
            |tab| {
                tab.core.symbol = "ETHUSDT".to_owned();
                tab.attach_for_test(FakePort::default());
            },
            0,
        ),
        (
            "another venue",
            |tab| {
                tab.core.feed_id = "elsewhere".to_owned();
                tab.attach_for_test(FakePort::default());
            },
            0,
        ),
        (
            "a recording's end",
            |tab| {
                (tab.paper.account_mut()).set_session_source(SessionSource::Replay);
                tab.attach_for_test(FakePort::default());
            },
            0,
        ),
    ];
    for (row, replace, kept) in rows {
        let mut tab = tab();
        let mut half = trade(1);
        half.price = Decimal::new(54_005, 1);
        tab.port.events.push_back(FeedEvent::Backfilled(vec![half]));
        tab.drain_feed(0);
        assert_eq!(tab.link.quote.tape_decimals, 1, "{row}: before");
        tab.link.quote.decimals = Some(2);
        replace(&mut tab);
        assert_eq!(tab.link.quote.tape_decimals, kept, "{row}");
        let said = (kept > 0).then_some(2);
        assert_eq!(tab.link.quote.decimals, said, "{row}: the venue's");
    }
}

/// A catalog entry that names its feeds prices a tab just opened as it does
/// one whose feed was attached again.
#[test]
fn a_cold_tab_prices_a_point_as_a_reattached_one() {
    fn point_value(tab: &mut TestTab) -> Option<Decimal> {
        let money = tab.paper.account_mut().symbol_money();
        money.map(|money| money.point_value)
    }
    fn attach(tab: &mut TestTab, feed: &str) {
        tab.core.feed_id = feed.to_owned();
        tab.attach_for_test(FakePort::default());
    }
    // The feed the entry names, and what a tab on `binance` reads.
    for (named, worth) in [("binance", Some(Decimal::new(2, 1))), ("elsewhere", None)] {
        let catalog = InstrumentCatalog::parse(&format!(
            "version = 1\n[instruments.BTCUSDT]\nfeeds = [\"{named}\"]\n\
             currency = \"BRL\"\npoint_value = \"0.2\"\nsize_step = \"1\"\n"
        ))
        .expect("catalog");
        let mut tab = tab();
        let account = tab.paper.account_mut();
        account.set_symbol("BTCUSDT");
        account.set_pnl_settings(PnlSettings {
            catalog: Arc::new(catalog),
            ..PnlSettings::default()
        });
        assert_eq!(point_value(&mut tab), worth, "{named}: cold");
        attach(&mut tab, "binance");
        assert_eq!(point_value(&mut tab), worth, "{named}: attached again");
        attach(&mut tab, "third");
        assert_eq!(point_value(&mut tab), None, "{named}: another feed");
        attach(&mut tab, "binance");
        assert_eq!(point_value(&mut tab), worth, "{named}: and back");
    }
}

/// The frame's settling step, which tells the price axes what they show.
fn settle_axes(tab: &mut TestTab) {
    let style = ChartStyle::default();
    tab.apply_pending_layout(0, &test_config(), &style, &mut PaneIdAllocator::new());
}

/// The flow pane's gutter after a frame whose newest bar closed at `price`.
fn gutter_after(tab: &mut TestTab, price: i64) -> f32 {
    settle_axes(tab);
    let bar = quantick_engine::Bar {
        close: Decimal::from(price),
        ..venue_candle(0, 0)
    };
    let near = (price as f64 - 1.0, price as f64 + 1.0);
    let view = tab
        .flow_pane
        .price_view_mut(quantick_orderflow::LaneSide::Trail);
    view.reset();
    view.follow(Some(&bar), near, Default::default());
    view.axis_metrics(Default::default(), false).gutter
}

/// A gutter fitted to a market keeps its width while the same one is rebuilt;
/// another symbol's prices fit it afresh.
#[test]
fn a_fitted_gutter_lasts_as_long_as_the_symbol() {
    type Rebuild = fn(&mut TestTab);
    let rows: [(&str, Rebuild, bool); 3] = [
        (
            "a replay seek",
            |tab| {
                tab.port.events.push_back(FeedEvent::Reset);
                tab.drain_feed(0);
            },
            true,
        ),
        (
            "a reload",
            |tab| {
                let mut spawn = |_: &quantick_stores::config::FeedConfig,
                                 _: &str,
                                 _: &MetaTraderSettings,
                                 _| FakePort::default();
                assert!(tab.reload_feed_with_spawn(&test_config(), &mut spawn));
            },
            true,
        ),
        (
            "another symbol",
            |tab| {
                tab.core.symbol = "ETHUSDT".to_owned();
                tab.reset_market_state();
            },
            false,
        ),
    ];
    for (row, rebuild, kept) in rows {
        let mut tab = tab();
        let wide = gutter_after(&mut tab, 10_000_000);
        rebuild(&mut tab);
        let after = gutter_after(&mut tab, 100_000);
        assert_eq!(after == wide, kept, "{row}: {wide} -> {after}");
    }
}

/// The axis is cut for the market's own prices: a fill, whatever average it
/// leaves, a stop resting on that average and the close all leave it as wide.
#[test]
fn a_position_never_moves_the_gutter() {
    use quantick_engine::Side;
    let mut tab = tab();
    let flat = gutter_after(&mut tab, 167_615);
    let print = |id, price| {
        let mut print = trade(id);
        print.price = Decimal::from(price);
        print
    };
    tab.paper.seed(&print(1, 167_610));
    tab.paper.desk.ticket.qty_text = "1".to_owned();
    for (id, price, words) in [(2, 167_610, "LONG 1"), (3, 167_615, "LONG 2 @ 167612.5")] {
        tab.paper.market(Side::Buy);
        tab.paper.on_trade(&print(id, price));
        assert_eq!(gutter_after(&mut tab, 167_615), flat, "{words}");
        let tag = |on_axis| tab.paper.account().position_tag(on_axis);
        assert_eq!(tag(true), Some(format!("SIM {words}")));
        let average = ["167610", "167612.5"][usize::from(id == 3)];
        let whole = format!(" @ {average}");
        assert!(tag(false).is_some_and(|tag| tag.ends_with(&whole)));
    }
    let stop = Some(Decimal::new(1_676_125, 1));
    let account = tab.paper.account_mut();
    account.set_position_bracket(stop, None).expect("it rests");
    assert_eq!(gutter_after(&mut tab, 167_615), flat, "a break-even stop");
    tab.paper.market(Side::Sell);
    tab.paper.market(Side::Sell);
    tab.paper.on_trade(&print(4, 167_620));
    assert!(tab.paper.account().venue().position().is_none());
    assert_eq!(gutter_after(&mut tab, 167_615), flat, "flat again");
}

/// What a port hands on (a recording) follows the market: a respawn of the
/// same one takes it over, a switch to another does not.
#[test]
fn only_a_respawn_of_the_same_market_takes_over_the_port() {
    let mut tab = tab();
    let config = test_config();
    reconnect_onto_fresh_feed(&mut tab);
    assert_eq!(tab.port.inherited, 1, "reconnect");
    assert!(tab.reload_feed(&config));
    assert_eq!(tab.port.inherited, 2, "reload");
    tab.core.symbol = "ETHUSDT".to_owned();
    assert!(tab.maybe_switch_feed(&config).applied());
    assert_eq!(tab.port.inherited, 0, "switch");
}
