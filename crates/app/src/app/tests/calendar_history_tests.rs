//! Daily, weekly and monthly time panes: the candle base they ask for, and
//! what they fold from it.
use super::*;
use quantick_engine::time_bucket::{DAY_MS, WEEK_MS};

/// Every queued candle request as `(interval_ms, span_ms, slice_ms)`.
fn drain_ohlcv_bases(commands: &mut mpsc::Receiver<FeedCommand>) -> Vec<(i64, i64, Option<i64>)> {
    let mut asked = Vec::new();
    while let Ok(command) = commands.try_recv() {
        if let FeedCommand::FetchOhlcv {
            interval_ms,
            span_ms,
            slice_ms,
            ..
        } = command
        {
            asked.push((interval_ms, span_ms, slice_ms));
        }
    }
    asked
}

/// Daily venue candles for the `count` days before the fixture's trades,
/// which start on 1970-01-01.
fn daily_history(count: i64) -> Vec<quantick_engine::Bar> {
    (-count..0)
        .map(|day| {
            let open_time = day * DAY_MS;
            quantick_engine::Bar {
                open_time,
                close_time: open_time + DAY_MS - 1,
                ..venue_candle(0, day.rem_euclid(5))
            }
        })
        .collect()
}

fn set_time_pane(app: &mut QuantickApp, interval_ms: i64) {
    let tab = app.active_tab_mut();
    tab.pane_mut(PaneSide::Time(0))
        .spec
        .retain(crate::state::BarSpec::Time(interval_ms));
    tab.apply_spec_changes();
    tab.apply_spec_changes();
}

fn answer(events: &mpsc::Sender<FeedEvent>, interval_ms: i64, bars: Vec<quantick_engine::Bar>) {
    events
        .try_send(FeedEvent::OhlcvHistory {
            interval_ms,
            bars,
            slice: quantick_feed::OhlcvSlice::Last { complete: true },
        })
        .unwrap();
}

/// A pane moved to 1w stops folding minutes: it asks the venue for years of
/// daily candles in one reply, and cuts them into weeks that open on Monday.
#[test]
fn a_weekly_pane_asks_for_daily_candles_and_folds_them_into_monday_weeks() {
    let ctx = egui::Context::default();
    let (mut app, events, mut commands) = history_app(&ctx);
    let opening = drain_ohlcv_bases(&mut commands);
    assert!(
        opening
            .iter()
            .all(|(interval, ..)| *interval == quantick_feed::OHLCV_BASE_INTERVAL_MS),
        "a minute pane asks for minutes: {opening:?}"
    );
    answer(
        &events,
        quantick_feed::OHLCV_BASE_INTERVAL_MS,
        venue_history(120),
    );
    app.drain_tabs();

    set_time_pane(&mut app, WEEK_MS);
    app.drain_tabs();
    assert_eq!(
        drain_ohlcv_bases(&mut commands),
        vec![(
            quantick_feed::OHLCV_DAILY_INTERVAL_MS,
            quantick_feed::DAILY_HISTORY_SPAN_MS,
            None
        )],
        "one unsliced request for five years of days"
    );

    // 35 days back from Thursday 1970-01-01: weeks open on the Mondays
    // 1969-11-24 (four of its days), then five whole weeks to 1969-12-29 —
    // the week the fixture's own trades open, which the trades own.
    answer(
        &events,
        quantick_feed::OHLCV_DAILY_INTERVAL_MS,
        daily_history(35),
    );
    app.drain_tabs();
    let tab = app.active_tab();
    let pane = tab.pane(PaneSide::Time(0));
    assert_eq!(pane.seam_slot(), 5, "five venue weeks before the seam week");
    assert_eq!(tab.core.session.venue_candles_held(), 35);
    // The record's start cuts into the first week, which holds four of its
    // days: it says so, and the whole weeks after it do not.
    let completeness = |slot: usize| {
        let bar = pane.closed_bar(slot).expect("a venue week");
        crate::control::chart::bar_snapshot(
            tab,
            pane,
            slot,
            bar,
            crate::control::chart::BarStateDto::Closed,
            &app.config,
        )
        .provenance
        .completeness
    };
    assert_eq!(completeness(0), "partial");
    assert_eq!(completeness(1), "complete");
    assert_eq!(pane.slot_open_time(0), Some(-38 * DAY_MS), "Monday 24 Nov");
}

/// The named calls reach the same calendar intervals the presets and the
/// quick switch do, and refuse one no control could produce.
#[test]
fn the_control_plane_sets_and_refuses_calendar_intervals() {
    let ctx = egui::Context::default();
    let (mut app, _events, _commands) = history_app(&ctx);
    let month = quantick_engine::time_bucket::CALENDAR_MONTH_MS;
    let changed = app
        .control_action(
            "layout.pane.set_bar_spec",
            1,
            crate::control::ActionOrigin::Human,
            serde_json::json!({ "pane": "1", "spec": "time:1mo" }),
        )
        .unwrap();
    assert_eq!(changed["changed"], true);
    app.active_tab_mut().apply_spec_changes();
    assert_eq!(
        app.active_tab().pane(PaneSide::Time(0)).series.state.spec(),
        &BarSpec::Time(month)
    );
    let weekly = app
        .control_action(
            "layout.pane.set_interval",
            2,
            crate::control::ActionOrigin::Human,
            serde_json::json!({ "pane": "1", "interval_ms": WEEK_MS }),
        )
        .unwrap();
    assert_eq!(weekly["changed"], true, "{weekly}");
    let refused = app
        .control_action(
            "layout.pane.set_bar_spec",
            1,
            crate::control::ActionOrigin::Human,
            serde_json::json!({ "pane": "1", "spec": "time:13mo" }),
        )
        .expect_err("thirteen months is no chart");
    assert!(refused.message.contains("13mo"), "{}", refused.message);
}

/// The seam day: Thursday 1970-01-08, the fixture's first trade at 06:14:01.
const SEAM_DAY: i64 = 7;
const FIRST_MINUTE: i64 = SEAM_DAY * 1_440 + 374;

/// Two hundred prints a minute apart from 06:14:01 on the seam day.
fn seam_day_trades() -> Vec<quantick_engine::Trade> {
    (FIRST_MINUTE..FIRST_MINUTE + 200)
        .map(minute_trade_at)
        .collect()
}

/// The venue's minutes from the day before the seam day to five minutes
/// past the first trade — the ones the trade overlaps included.
fn minutes_to_the_seam() -> Vec<quantick_engine::Bar> {
    venue_history_range((SEAM_DAY - 1) * 1_440, FIRST_MINUTE + 5)
}

/// Venue candles that land before the first print are trimmed and led
/// against the prints when they arrive, not left overlapping them.
#[test]
fn venue_candles_ahead_of_the_first_print_meet_it_at_the_seam() {
    let ctx = egui::Context::default();
    let (mut app, events, mut commands) = app_backfilled_with(&ctx, Vec::new());
    let minute = quantick_feed::OHLCV_BASE_INTERVAL_MS;
    let five = 5 * minute;
    set_time_pane(&mut app, five);
    drain_ohlcv_bases(&mut commands);
    answer(&events, minute, minutes_to_the_seam());
    app.drain_tabs();
    assert_eq!(
        app.active_tab().core.session.venue_candles_held(),
        minutes_to_the_seam().len()
    );
    events
        .try_send(FeedEvent::Backfilled(seam_day_trades()))
        .unwrap();
    app.drain_tabs();
    let pane = app.active_tab().pane(PaneSide::Time(0));
    let seam = pane.seam_slot();
    assert_eq!(
        pane.slot_open_time(seam),
        Some((FIRST_MINUTE - 4) * minute),
        "the bucket the first print opened, led in by the venue's minutes"
    );
    assert!(pane.series.state.venue_lead().is_some());
    assert!(
        pane.slot_open_time(seam - 1) < pane.slot_open_time(seam),
        "nothing overlaps the seam"
    );
}
