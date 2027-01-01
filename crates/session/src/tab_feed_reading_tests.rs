//! What a tab reads off its feed and its market clock: the port's notices
//! and readings, the tape's age, and the clocks the tape and the countdown
//! run on, live and replayed.

use super::test_support::{FakePort, play_detached, set_position_ms, tab, trade};
use quantick_chart::connection_state::Link;
use quantick_engine::bar_registry::definitions::TIME;
use quantick_layers::OrderflowSwitch;
use quantick_sources::config::FeedCapabilities;
use quantick_sources::feed_event::{FeedConnectionState, FeedNotice};
use quantick_sources::timing::FeedLatency;

/// A tab with the tape-only layer switched on.
fn enable_tape_only(tab: &mut super::test_support::TestTab) {
    tab.tape_mut().switch_layer(OrderflowSwitch::TapeOnly, true);
}

/// A recording of three prints ten seconds apart.
fn clock_session(text: &str) -> quantick_replay::Session {
    quantick_replay::Session::from_text(
        std::path::Path::new("WINV26/2026-09-22.csv"),
        text,
        quantick_replay::ParseOptions::default(),
    )
    .expect("clock fixture is a valid recording")
}

/// What a time pane's price tag reads with the tab's market clock, as the
/// canvas hands it to every pane.
fn time_left(tab: &super::test_support::TestTab) -> Option<i64> {
    let clock_ms = tab.tape().market_now_ms();
    match tab.flow_pane.series.state.bar_progress_at(clock_ms)? {
        quantick_chart::bar_progress::BarProgressReading::Remaining { remaining_ms, .. } => {
            Some(remaining_ms)
        }
        other => panic!("a time pane counts down, not {other:?}"),
    }
}

/// Wiring only: the feed state owns which notice wins (`quantick_session::feed_state`).
#[test]
fn the_tab_drains_its_feed_notices_onto_the_link() {
    let mut tab = tab();
    let down = FeedNotice::attention("MetaTrader 5 is not running", "Log in.");
    tab.port.notices.push_back(down.clone());
    tab.drain_notices();
    assert_eq!(tab.link.notice, down);
}

/// The latency port, end to end through a tab: what the provider publishes
/// on its port reaches the tab's state only when the window tells it, and a
/// provider that stops splitting its chain takes the split away again.
#[test]
fn a_tab_reads_the_split_its_provider_publishes_and_nothing_more() {
    let mut tab = tab();
    tab.attach_for_test(FakePort::default());
    assert_eq!(
        tab.link.latency_split(),
        None,
        "a feed that has published nothing yet has nothing to report"
    );

    let split = FeedLatency {
        arrival_lag_ms: 18_112,
        source_lag_ms: Some(17_980),
        source_lag_peak_ms: Some(18_400),
        transport_lag_ms: Some(132),
        hop: Some("MT5"),
        prints: 64,
    };
    tab.port.latency = Some(split);
    assert_eq!(
        tab.link.latency_split(),
        None,
        "the state holds what it was told, not what the port says now"
    );
    tab.tell_feed();
    assert_eq!(tab.link.latency_split(), Some(split));

    // A provider that cannot cut its own chain leaves the cell exactly as
    // it has always been — never a breakdown of zeros nobody measured.
    tab.port.latency = None;
    tab.tell_feed();
    assert_eq!(tab.link.latency_split(), None);
}

#[test]
fn a_quote_driven_feed_says_so_where_the_side_note_goes() {
    let mut tab = tab();
    // What a live Tickmill US500 session publishes once its bridge says hello.
    tab.port.capabilities = Some(FeedCapabilities {
        transport: true,
        ..FeedCapabilities::none()
    });
    tab.tell_feed();

    // Wiring only (the wording is `AppConfig::print_note`'s): the tab hands
    // the running feed's capabilities, not the provider name, to the note.
    let (label, _) = tab
        .side_note(&super::test_support::test_config())
        .expect("a quote-driven feed discloses itself");
    assert_eq!(label, "prints: quote-derived");
}

/// The gap the removed `Stalled` state used to cover: a transport that
/// stays open and stops delivering. No error, no disconnect, and the
/// stored arrival figure never ages — only the tape's own age does. How the
/// status bar words these is the shell's test.
#[test]
fn a_quiet_tape_ages_while_arrival_stays_frozen() {
    let mut tab = tab();
    tab.link.feed_connection = FeedConnectionState::Connected;
    let trade = trade(1);
    tab.ingest_live_trade_at(&trade, trade.timestamp_ms + 42);

    // A moment later: fresh.
    let fresh = tab
        .tape_age_at(trade.timestamp_ms + 500)
        .expect("a live tape has an age");
    assert_eq!(tab.link.trade_arrival_ms(), Some(42));

    // A minute of silence on the same open socket.
    let stale = tab
        .tape_age_at(trade.timestamp_ms + 60_000)
        .expect("still a tape, just an old one");
    assert!(stale > fresh, "{stale} ms against {fresh} ms");
    assert_eq!(
        tab.link.trade_arrival_ms(),
        Some(42),
        "the arrival observation is frozen, which is why it cannot report this"
    );
}

#[test]
fn replay_clock_uses_applied_prints_to_bound_playhead_motion_and_pause() {
    let session = clock_session(
        "# quantick-replay 1\n# symbol=WINV26\n# timezone=UTC\n# side_source=venue_flags\nDate,Time,Price,Bid,Ask,Volume,Side\n2026-09-22,09:00:00.000,187000,186995,187005,10,B\n2026-09-22,09:00:10.000,187005,187000,187010,20,S\n2026-09-22,09:00:20.000,187010,187005,187015,30,B\n",
    );
    let first = session.trades[0].clone();
    let second = session.trades[1].clone();
    let start = first.timestamp_ms;
    let mut tab = tab();
    enable_tape_only(&mut tab);
    play_detached(&mut tab, session);
    tab.flow_pane.ingest_backfill(&[first]);

    set_position_ms(&mut tab, start + 1_000);

    tab.tell_feed();
    tab.update_tape_clock_at(10_000);
    assert_eq!(tab.tape().lane_now_ms(), Some(start + 1_000));
    // No playhead movement while paused; wall time must not move the tape.
    tab.update_tape_clock_at(50_000);
    assert_eq!(tab.tape().lane_now_ms(), Some(start + 1_000));
    // The playhead includes its speed multiplier already.
    set_position_ms(&mut tab, start + 6_000);
    tab.tell_feed();
    tab.update_tape_clock_at(51_000);
    assert_eq!(tab.tape().lane_now_ms(), Some(start + 6_000));
    // A released batch has not reached the application yet.
    set_position_ms(&mut tab, start + 19_000);
    tab.tell_feed();
    tab.update_tape_clock_at(52_000);
    assert_eq!(tab.tape().lane_now_ms(), Some(start + 10_000));
    tab.ingest_live_trade_at(&second, 52_000);
    tab.update_tape_clock_at(52_016);
    assert_eq!(tab.tape().lane_now_ms(), Some(start + 19_000));
}

/// A quiet tape's window stops once the last print has walked 45 % of it, and
/// what the worker hears is the same hold. Which links hold, and the print
/// that frees one, are `quantick_chart::market_fold`'s and
/// `quantick_orderflow::pane_tape`'s tests.
#[test]
fn a_tape_with_nothing_coming_holds_its_window_for_the_lane_and_the_worker() {
    let mut tab = tab();
    enable_tape_only(&mut tab);
    let print = trade(1);
    tab.ingest_live_trade_at(&print, 10_000);
    tab.update_tape_clock_at(10_000);
    let window = tab
        .tape()
        .live_lane_window_ms(tab.flow_pane.series.state.bars());
    let cap = print.timestamp_ms + window * 45 / 100;
    tab.update_tape_clock_at(10_000 + u64::try_from(window).unwrap() * 4);
    let pane = &mut *tab.flow_pane;
    let view = pane.orderflow.as_mut().unwrap();
    view.hold_tape_window(Some(Link::Quiet), &pane.series.state);
    assert_eq!(tab.tape().lane_now_ms(), Some(cap));
    assert_eq!(tab.tape().cached_live_end_ms(), Some(cap));
}

/// A time bar counts down on the market clock with no tape layer on: live
/// it runs on the host's time between prints, replayed it stands on the
/// playhead and stops while the replay is paused.
#[test]
fn the_time_countdown_reads_the_market_clock_live_and_replayed() {
    let mut tab = tab();
    tab.flow_pane.set_spec(TIME.of(60_000));
    let print = trade(1);
    tab.ingest_live_trade_at(&print, 10_000);
    tab.update_tape_clock_at(10_000);
    assert_eq!(time_left(&tab), Some(60_000 - print.timestamp_ms));
    tab.update_tape_clock_at(17_000);
    assert_eq!(
        time_left(&tab),
        Some(60_000 - print.timestamp_ms - 7_000),
        "no print came"
    );

    let session = clock_session(
        "# quantick-replay 1\n# symbol=WINV26\n# timezone=UTC\n# side_source=venue_flags\nDate,Time,Price,Bid,Ask,Volume,Side\n2026-09-22,09:00:05.000,187000,186995,187005,10,B\n2026-09-22,09:00:50.000,187005,187000,187010,20,S\n",
    );
    let first = session.trades[0].clone();
    let mut tab = super::test_support::tab();
    tab.flow_pane.set_spec(TIME.of(60_000));
    play_detached(&mut tab, session);
    tab.flow_pane.ingest_backfill(std::slice::from_ref(&first));
    set_position_ms(&mut tab, first.timestamp_ms + 20_000);
    tab.tell_feed();
    tab.update_tape_clock_at(10_000);
    assert_eq!(time_left(&tab), Some(35_000), "09:00:25 of a 09:00 bar");
    tab.update_tape_clock_at(40_000);
    assert_eq!(
        time_left(&tab),
        Some(35_000),
        "a paused replay's countdown stands"
    );
}

#[test]
fn the_native_split_tape_runs_on_the_market_clock() {
    let mut tab = tab();
    assert!(tab.tape_mut().apply_preset("mini index regions"));
    let config = tab.tape().cached_config();
    assert!(config.native_tape() && !config.tape_only());
    let print = trade(1);
    tab.ingest_live_trade_at(&print, 10_000);
    tab.update_tape_clock_at(10_000);
    let first = tab.tape().lane_now_ms();
    assert!(first.is_some(), "the native tape has a clock");
    tab.update_tape_clock_at(12_000);
    assert!(tab.tape().lane_now_ms() > first);
}

/// Attaching a recording tells the account its day: the replay's lock counts
/// the file's date from its own first print, not from the day joined in front.
#[test]
fn an_attached_recording_dates_the_lock_day_by_its_file_from_its_own_first_print() {
    use quantick_paper::route::Route;
    use quantick_paper::trading_lock::{LockHandle, LockRules, TradingLock};
    let mut session = clock_session(
        "# quantick-replay 1\n# timezone=+00:00\n\
         Date,Time,Price,Volume,Side\n\
         2026-09-20,21:00:00.000,100,1,B\n\
         2026-09-21,21:00:00.000,100,1,B\n",
    );
    session.day_before = Some(quantick_replay::JoinedDay {
        gaps: Vec::new(),
        path: "WINV26/2026-09-21.csv".into(),
        date: None,
        prints: 1,
    });
    let prints = session.trades.clone();
    let mut tab = tab();
    let lock = LockHandle::new(TradingLock::new(LockRules::default(), None));
    tab.paper.account_mut().set_trading_lock(lock);
    tab.attach_for_test(FakePort {
        recording: Some(std::sync::Arc::new(session)),
        ..FakePort::default()
    });
    // The file is named 2026-09-22; neither print is dated so.
    for (print, date) in prints.iter().zip(["2026-09-20", "2026-09-22"]) {
        tab.paper.seed(print);
        let lock = tab.paper.account_mut().lock_on(Route::Sim).expect("set");
        assert_eq!(lock.report().session_date.as_deref(), Some(date));
    }
}
