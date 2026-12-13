use super::*;

use std::path::PathBuf;

use quantick_engine::{Side, Trade};
use quantick_replay::ParseOptions;
use rust_decimal::Decimal;

/// The transport's clock reads the recording's timezone, and a held handle
/// reads the time under it while the playhead has not moved.
#[test]
fn the_clock_names_the_held_time_in_the_sessions_own_timezone() {
    let text = "# symbol=TEST\n# timezone=-03:00\nDate,Time,Price,Volume,Side\n\
                    2026-03-16,10:00:00.000,100,1,B\n\
                    2026-03-16,12:00:00.000,101,1,B\n";
    let session = Session::from_text(
        &PathBuf::from("replay/TEST/20260316.csv"),
        text,
        ParseOptions::default(),
    )
    .expect("a valid session");
    let link = ReplayLink::detached(session);
    assert_eq!(link.clock_text(None), "10:00:00", "the playhead, unheld");
    assert_eq!(link.clock_text(Some(0.5)), "11:00:00");
    assert_eq!(link.clock_text(Some(1.0)), "12:00:00");
    assert_eq!(link.clock_text(None), "10:00:00", "holding moved nothing");
}

/// The tape's clock stands on the playhead, and the next print is the one
/// after however many the chart applied; past the end there is none.
#[test]
fn the_tape_clock_reads_the_print_after_the_applied_cursor() {
    let link = ReplayLink::detached(Session::clone(&session(3)));
    let start_ms = link.status.position_ms();
    let times: Vec<i64> = link.session.trades.iter().map(|t| t.timestamp_ms).collect();
    assert_eq!(link.clock_after(0), (start_ms, Some(times[0])));
    assert_eq!(link.clock_after(2), (start_ms, Some(times[2])));
    assert_eq!(link.clock_after(3), (start_ms, None));
}

/// `count` prints 10 ms apart from 10:00:00, so a session of any length
/// still moves strictly forward in time — which is what the format demands.
fn session(count: usize) -> Arc<Session> {
    let mut text = String::from("# symbol=TEST\nDate,Time,Price,Volume,Side\n");
    for i in 0..count {
        let ms = i as i64 * 10;
        text.push_str(&format!(
            "2026-03-16,{:02}:{:02}:{:02}.{:03},{},1,B\n",
            10 + ms / 3_600_000,
            (ms / 60_000) % 60,
            (ms / 1_000) % 60,
            ms % 1_000,
            100 + i
        ));
    }
    Arc::new(
        Session::from_text(
            &PathBuf::from("replay/TEST/20260316.csv"),
            &text,
            ParseOptions::default(),
        )
        .expect("session"),
    )
}

/// The same session, with `minutes` of broker candles downloaded beside it.
///
/// The candles sit in the hour before the tape starts, which is where a
/// real context file sits: the market's past, never overlapping the
/// recording.
fn session_with_context(count: usize, minutes: i64) -> Arc<Session> {
    let mut session = Session::clone(&session(count));
    let first = session.start_ms();
    let mut text = String::from("# interval_ms=60000\nDate,Time,Open,High,Low,Close,Volume\n");
    for i in 0..minutes {
        // Counting backwards from the print before the tape opens.
        let stamp = first - (minutes - i) * 60_000;
        let (date, time) = quantick_replay::format::format_datetime(
            stamp,
            quantick_replay::format::UtcOffset::UTC,
        );
        text.push_str(&format!("{date},{time},100,110,90,105,7\n"));
    }
    session.context = Some(quantick_replay::parse_context(&text).expect("context fixture"));
    Arc::new(session)
}

/// Drain the next candle reply, or fail the test rather than hang.
fn next_candles(handle: &mut FeedHandle) -> (i64, Vec<quantick_engine::Bar>, bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        assert!(
            Instant::now() < deadline,
            "no reply: a pane would hang here"
        );
        match handle.events.try_recv() {
            Ok(FeedEvent::OhlcvHistory {
                interval_ms,
                bars,
                slice,
            }) => {
                // A recording always answers once and for all; the helper
                // would be hiding a second reply if one ever appeared.
                let crate::OhlcvSlice::Last { complete } = slice else {
                    panic!("a recording must answer with a single closing slice");
                };
                break (interval_ms, bars, complete);
            }
            Ok(_) => {}
            Err(mpsc::error::TryRecvError::Empty) => std::thread::sleep(TICK_PAUSED),
            Err(mpsc::error::TryRecvError::Disconnected) => panic!("worker gone"),
        }
    }
}

/// A recording must not claim it can page *trades*.
///
/// The tape in the file is the whole of it and there is no venue behind it
/// to ask for more prints — the comment above `spawn`'s capability block
/// has always said so. Declaring `history_paging` from the presence of a
/// *candle* file put the trade reach, the page-size box and a live
/// "+ older" button in front of the trader over a source that answers
/// every one of them with an empty block. That is the facade this test
/// exists to keep shut.
#[test]
fn a_recording_never_claims_to_page_trades() {
    // Every shape a recording comes in, the joined day included: that one
    // hands the trader the day before through the *opening backfill*, once,
    // and never through a request — so it is more tape behind the chart and
    // still nothing this source could page if asked.
    for session in [
        session(4),
        session_with_context(4, 90),
        session_with_day_before(4, 2),
    ] {
        let handle = spawn(ReplayRequest {
            session: Arc::clone(&session),
            options: ReplayOptions {
                speed: 1.0,
                autoplay: false,
                ..ReplayOptions::default()
            },
        });
        let capabilities = *handle.capabilities.borrow();
        assert!(
            !capabilities.history_paging,
            "a recording has no older trades to serve — not with a context                  file beside it, and not with the day before joined in front"
        );
        assert_eq!(
            capabilities.ohlcv_history,
            session.context.is_some(),
            "candles are the record a recording *can* page, and only when \
                 one was downloaded beside it"
        );
    }
}

/// The behaviour that used to ride on `LoadOlder`, on the request that
/// actually answers with candles.
///
/// The reachable half of it, which is narrower than it first looks.
/// `ohlcv_history` is fixed at spawn from `session.context.is_some()` and
/// the channel is never updated, so a recording opened with *no* context
/// file has no candle capability for the rest of the session and the app
/// will not send this request at all — the old `LoadOlder` path could not
/// reach that case either, since `history_paging` was the same expression.
/// What both could always do, and what this proves, is pick up a file that
/// **grew**: the trader downloads more of the run-up from inside the
/// replay, and the copy parsed when the session opened is short.
#[test]
fn the_candle_reach_picks_up_a_run_up_that_grew_since_the_session_opened() {
    let dir = scratch_dir("grew");
    let path = dir.join("20260316.csv");
    let mut tape = String::from("# symbol=TEST\nDate,Time,Price,Volume,Side\n");
    for i in 0..4_i64 {
        tape.push_str(&format!("2026-03-16,10:00:0{i}.000,{},1,B\n", 100 + i));
    }
    std::fs::write(&path, &tape).expect("tape on disk");
    let context_path = quantick_replay::context_path(&path);

    // Opened with a short run-up: two candles, so the capability is on.
    std::fs::write(&context_path, context_text(&path, &tape, 2)).expect("short context");
    // `load`, not `from_text`: the sidecar is attached by the loader that
    // touches the disk, which is the path the session browser takes.
    let session = Arc::new(Session::load(&path, ParseOptions::default()).expect("session"));
    let short = session
        .context
        .as_ref()
        .expect("the file beside the tape was parsed at open");
    assert_eq!(short.bars.len(), 2, "what the session opened holding");

    let mut handle = spawn(ReplayRequest {
        session: Arc::clone(&session),
        options: ReplayOptions {
            speed: 1.0,
            autoplay: false,
            ..ReplayOptions::default()
        },
    });
    assert!(
        handle.capabilities.borrow().ohlcv_history,
        "a recording with a run-up beside it serves candles"
    );

    // The trader downloads more of it while the replay is open.
    std::fs::write(&context_path, context_text(&path, &tape, 5)).expect("grown context");

    handle
        .commands
        .blocking_send(FeedCommand::FetchOhlcv {
            interval_ms: crate::OHLCV_BASE_INTERVAL_MS,
            span_ms: crate::TIME_HISTORY_SPAN_MS,
            before_ms: None,
            slice_ms: None,
        })
        .expect("worker alive");

    let (interval_ms, bars, _complete) = next_candles(&mut handle);
    assert_eq!(interval_ms, crate::OHLCV_BASE_INTERVAL_MS);
    assert_eq!(
        bars.len(),
        5,
        "the run-up as it stands on disk now, not the copy taken at open"
    );
}

/// A scratch directory of this test's own, which removes itself.
///
/// The caller holds the value for as long as the files matter; see
/// [`crate::scratch`] for why the folder can no longer be inherited by a
/// later run that happens to draw the same process id.
fn scratch_dir(name: &str) -> crate::scratch::ScratchDir {
    crate::scratch::ScratchDir::new(name)
}

/// `minutes` of broker candles in the hour before a tape starts — where a
/// real context file sits: the market's past, never overlapping the
/// recording.
fn context_text(path: &std::path::Path, tape: &str, minutes: i64) -> String {
    let first = Session::from_text(path, tape, ParseOptions::default())
        .expect("session")
        .start_ms();
    let mut text = String::from("# interval_ms=60000\nDate,Time,Open,High,Low,Close,Volume\n");
    for i in 0..minutes {
        let (date, time) = quantick_replay::format::format_datetime(
            first - (minutes - i) * 60_000,
            quantick_replay::format::UtcOffset::UTC,
        );
        text.push_str(&format!("{date},{time},100,110,90,105,7\n"));
    }
    text
}

#[test]
fn a_downloaded_context_answers_the_candle_request() {
    let mut handle = spawn(ReplayRequest {
        session: session_with_context(4, 90),
        options: ReplayOptions {
            speed: 1.0,
            autoplay: false,
            skip_idle_over_ms: None,
        },
    });
    assert!(
        handle.capabilities.borrow().ohlcv_history,
        "the capability follows the file on disk, not the fact this is a replay"
    );

    handle
        .commands
        .blocking_send(FeedCommand::FetchOhlcv {
            interval_ms: crate::OHLCV_BASE_INTERVAL_MS,
            span_ms: crate::TIME_HISTORY_SPAN_MS,
            slice_ms: None,
            before_ms: None,
        })
        .expect("the worker is listening");

    let (interval_ms, bars, complete) = next_candles(&mut handle);
    assert_eq!(
        interval_ms, 60_000,
        "the interval is the file's, not assumed"
    );
    assert_eq!(bars.len(), 90);
    assert!(
        complete,
        "the whole downloaded context fits inside the span asked for"
    );
    assert!(
        bars.windows(2).all(|w| w[0].open_time < w[1].open_time),
        "candles run forwards"
    );
    // Broker candles have no aggressor split, all the way to the chart.
    assert!(bars.iter().all(|b| b.delta() == Decimal::ZERO));
}

/// Asking for the run-up mid-replay must not cost the trader their place.
///
/// This test used to drive `LoadOlder`, because a recording used to claim
/// it could page trades. It cannot, and never could — the tape in the file
/// is the whole of it. The invariant it was really about is the playhead,
/// and that belongs on the request a recording actually serves.
#[test]
fn the_candle_reach_never_moves_the_playhead() {
    let session = session_with_context(400, 90);
    let mut handle = spawn(ReplayRequest {
        session: Arc::clone(&session),
        options: ReplayOptions {
            speed: 1.0,
            autoplay: true,
            skip_idle_over_ms: None,
        },
    });
    let link = handle.replay.clone().expect("replay link");
    assert!(
        handle.capabilities.borrow().ohlcv_history,
        "there is context on disk to pick up, so the candle reach is offered"
    );

    // Let playback get under way, then ask for more history mid-replay.
    let deadline = Instant::now() + Duration::from_secs(5);
    while link.status.played() == 0 && Instant::now() < deadline {
        std::thread::sleep(TICK_PLAYING);
    }
    let before = link.status.played();
    assert!(before > 0, "playback started");

    handle
        .commands
        .blocking_send(FeedCommand::FetchOhlcv {
            interval_ms: crate::OHLCV_BASE_INTERVAL_MS,
            span_ms: crate::TIME_HISTORY_SPAN_MS,
            before_ms: None,
            slice_ms: None,
        })
        .expect("the worker is listening");

    let (_, bars, _) = next_candles(&mut handle);
    assert!(!bars.is_empty(), "the reply carries candles, not trades");
    assert!(
        link.status.is_playing(),
        "asking for history never pauses the tape"
    );
    assert!(
        link.status.played() >= before,
        "and never rewinds it: the trader keeps their place"
    );
}

/// A `LoadOlder` that reaches a recording anyway — queued before a source
/// switch, or sent by an operator through `QUANTICK_LOAD_OLDER` — is still
/// answered, and answered empty.
///
/// The UI raises a wait on every one of these and only a reply lowers it.
/// A spinner left turning over a record that will never grow is the same
/// dishonesty as the button that used to offer the gesture, in a smaller
/// place.
#[test]
fn a_load_older_that_arrives_anyway_is_answered_rather_than_dropped() {
    let mut handle = spawn(ReplayRequest {
        session: session_with_context(4, 90),
        options: ReplayOptions {
            speed: 1.0,
            autoplay: false,
            skip_idle_over_ms: None,
        },
    });
    handle
        .commands
        .blocking_send(FeedCommand::LoadOlder { count: 2_000 })
        .expect("the worker is listening");

    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        assert!(
            Instant::now() < deadline,
            "no reply: the loading indicator would turn forever"
        );
        match handle.events.try_recv() {
            Ok(FeedEvent::HistoryPrepended(trades)) => {
                assert!(
                    trades.is_empty(),
                    "a recording has no older print to hand back"
                );
                break;
            }
            Ok(_) => {}
            Err(mpsc::error::TryRecvError::Empty) => std::thread::sleep(TICK_PAUSED),
            Err(mpsc::error::TryRecvError::Disconnected) => panic!("worker gone"),
        }
    }
}

#[test]
fn a_span_shorter_than_the_context_says_there_is_more_before_it() {
    // The span is measured back from the recording's own first print, not
    // from the wall clock: a session recorded in March is replayed today,
    // and "the last hour" has to mean the market's hour.
    let mut handle = spawn(ReplayRequest {
        session: session_with_context(4, 90),
        options: ReplayOptions {
            speed: 1.0,
            autoplay: false,
            skip_idle_over_ms: None,
        },
    });
    handle
        .commands
        .blocking_send(FeedCommand::FetchOhlcv {
            interval_ms: crate::OHLCV_BASE_INTERVAL_MS,
            span_ms: 30 * 60_000,
            slice_ms: None,
            before_ms: None,
        })
        .expect("the worker is listening");

    let (_, bars, complete) = next_candles(&mut handle);
    assert_eq!(bars.len(), 30, "only the candles inside the span");
    assert!(
        !complete,
        "there is more market before the first bar, and the pane must be told"
    );
}

/// "Load older" on a recording reaches further back into the same context
/// file. Nothing in the run-up is a venue call, so this is purely about
/// where the window is placed: the first request takes the span ending at
/// the recording's first print, and the second takes the span ending just
/// before what that returned — meeting it exactly, never overlapping it.
#[test]
fn asking_for_older_context_reaches_past_the_span_already_answered() {
    let session = session_with_context(4, 90);
    let first_print = session.start_ms();
    let context = session.context.clone();
    let span = 30 * 60_000;

    let newest = match context_reply(context.as_ref(), first_print, span, None) {
        FeedEvent::OhlcvHistory { bars, .. } => bars,
        _ => panic!("a candle request is answered with candles"),
    };
    assert_eq!(newest.len(), 30, "the span ending at the first print");
    let oldest_held = newest.first().expect("30 bars").open_time;

    let older = match context_reply(context.as_ref(), first_print, span, Some(oldest_held - 1)) {
        FeedEvent::OhlcvHistory { bars, .. } => bars,
        _ => panic!("a candle request is answered with candles"),
    };
    assert_eq!(older.len(), 30, "another span of the run-up");
    assert!(
        older.iter().all(|bar| bar.open_time < oldest_held),
        "and every bar of it is older than what was already held"
    );
}

/// The same session, with its first `joined` prints declared as the day
/// before it — the shape `Session::load_with_day_before` produces.
fn session_with_day_before(count: usize, joined: usize) -> Arc<Session> {
    let mut session = Session::clone(&session(count));
    session.day_before = Some(quantick_replay::JoinedDay {
        path: PathBuf::from("replay/TEST/20260313.csv"),
        date: quantick_replay::SessionDate::parse("20260313"),
        prints: joined,
    });
    Arc::new(session)
}

/// Drain up to the next backfill, or fail the test rather than hang.
fn next_backfill(handle: &mut FeedHandle) -> Vec<Trade> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        assert!(
            Instant::now() < deadline,
            "no backfill: the chart would wait"
        );
        match handle.events.try_recv() {
            Ok(FeedEvent::Backfilled(batch)) => break batch,
            Ok(_) => {}
            Err(mpsc::error::TryRecvError::Empty) => std::thread::sleep(TICK_PAUSED),
            Err(mpsc::error::TryRecvError::Disconnected) => panic!("worker gone"),
        }
    }
}

/// What the trader who asked for this feature gets: yesterday's order flow
/// already on the chart, the playhead parked on today's first print, and
/// nothing moving until they say so.
#[test]
fn a_joined_day_opens_on_the_chart_with_the_tape_waiting() {
    let session = session_with_day_before(40, 12);
    let expected_open = session.trades[12].timestamp_ms;
    let mut handle = spawn(ReplayRequest {
        session,
        options: ReplayOptions::default(),
    });
    let link = handle.replay.clone().expect("replay link");

    let opening = next_backfill(&mut handle);
    assert_eq!(
        opening.len(),
        12,
        "the day before is handed over as history, whole"
    );
    assert!(
        !link.status.is_playing(),
        "and the default is to wait for the trader"
    );
    assert_eq!(link.status.played(), 12, "parked past what is on the chart");
    assert_eq!(
        link.day_prints(),
        (0, 28),
        "and the session's own day has not started — the one pair the \
             transport bar and the control plane both read"
    );
    assert_eq!(
        link.status.start_ms(),
        expected_open,
        "the session opens on its own day, not on the joined one"
    );
    assert_eq!(link.status.progress(), 0.0, "at the open, not half way");
}

#[test]
fn a_session_with_nothing_joined_still_opens_on_an_empty_chart() {
    let mut handle = spawn(ReplayRequest {
        session: session(20),
        options: ReplayOptions::default(),
    });
    assert!(
        next_backfill(&mut handle).is_empty(),
        "today's behaviour, unchanged, when there is no day before"
    );
    let link = handle.replay.clone().expect("replay link");
    assert_eq!(link.status.played(), 0);
}

#[test]
fn playing_a_joined_session_releases_only_the_day_that_was_chosen() {
    let mut handle = spawn(ReplayRequest {
        session: session_with_day_before(40, 12),
        options: ReplayOptions {
            speed: 50.0,
            autoplay: true,
            skip_idle_over_ms: Some(2_000),
        },
    });
    // The opening backfill is the joined day; everything after it is the
    // session playing. 40 prints, 12 of them already on the chart.
    let opening = next_backfill(&mut handle);
    assert_eq!(opening.len(), 12);
    let played = collect(&mut handle, 28);
    assert_eq!(played.len(), 28, "the day, and never the day before again");
    assert_eq!(
        played[0].price,
        Decimal::from(112),
        "play begins on the day's own first print"
    );
}

#[test]
fn restarting_a_joined_session_puts_the_day_before_back_and_no_more() {
    let mut handle = spawn(ReplayRequest {
        session: session_with_day_before(40, 12),
        options: ReplayOptions {
            speed: 50.0,
            autoplay: true,
            skip_idle_over_ms: Some(2_000),
        },
    });
    let link = handle.replay.clone().expect("replay link");
    let deadline = Instant::now() + Duration::from_secs(5);
    while link.status.played() <= 12 && Instant::now() < deadline {
        std::thread::sleep(TICK_PLAYING);
    }
    assert!(link.status.played() > 12, "playback started");

    handle
        .commands
        .blocking_send(FeedCommand::Replay(ReplayControl::Restart))
        .expect("the worker is listening");

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut saw_reset = false;
    let mut history = Vec::new();
    while Instant::now() < deadline {
        match handle.events.try_recv() {
            Ok(FeedEvent::Reset) => saw_reset = true,
            Ok(FeedEvent::Backfilled(batch)) if saw_reset => {
                history = batch;
                break;
            }
            Ok(_) => {}
            Err(mpsc::error::TryRecvError::Empty) => std::thread::sleep(TICK_PLAYING),
            Err(mpsc::error::TryRecvError::Disconnected) => break,
        }
    }
    assert!(saw_reset, "a restart rebuilds the chart");
    assert_eq!(
        history.len(),
        12,
        "back to the day's open, with yesterday still behind it"
    );
}

/// Drain events until `want` trades have arrived or the deadline passes.
fn collect(handle: &mut FeedHandle, want: usize) -> Vec<Trade> {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut trades = Vec::new();
    while trades.len() < want && Instant::now() < deadline {
        match handle.events.try_recv() {
            Ok(FeedEvent::LiveBatch(batch)) => trades.extend(batch),
            Ok(FeedEvent::Live(trade)) => trades.push(trade),
            Ok(FeedEvent::Backfilled(batch)) => trades.extend(batch),
            Ok(_) => {}
            Err(mpsc::error::TryRecvError::Empty) => std::thread::sleep(TICK_PLAYING),
            Err(mpsc::error::TryRecvError::Disconnected) => break,
        }
    }
    trades
}

#[test]
fn a_session_plays_out_through_the_live_channel() {
    let session = session(30);
    let mut handle = spawn(ReplayRequest {
        session,
        options: ReplayOptions {
            // 30 s of market time; at 50× that is well under a second.
            speed: 50.0,
            autoplay: true,
            skip_idle_over_ms: Some(2_000),
        },
    });
    let trades = collect(&mut handle, 30);
    assert_eq!(trades.len(), 30);
    assert_eq!(trades[0].price, Decimal::from(100));
    assert_eq!(trades[29].price, Decimal::from(129));
    assert!(
        trades
            .windows(2)
            .all(|w| w[0].timestamp_ms <= w[1].timestamp_ms)
    );

    let link = handle.replay.as_ref().expect("replay link");
    assert_eq!(link.symbol(), "TEST");
    assert_eq!(link.status.total(), 30);
}

#[test]
fn a_paused_session_releases_nothing_until_play() {
    let mut handle = spawn(ReplayRequest {
        session: session(20),
        options: ReplayOptions {
            speed: 50.0,
            autoplay: false,
            ..Default::default()
        },
    });
    let link = handle.replay.clone().expect("replay link");
    assert!(!link.status.is_playing());

    std::thread::sleep(Duration::from_millis(60));
    assert!(collect(&mut handle, 1).is_empty(), "paused feed is silent");

    handle
        .commands
        .blocking_send(FeedCommand::Replay(ReplayControl::Play))
        .unwrap();
    assert_eq!(collect(&mut handle, 20).len(), 20);
    assert!(link.status.is_finished());
    assert_eq!(link.status.progress(), 1.0);
}

#[test]
fn seeking_resets_the_chart_and_resends_history() {
    let mut handle = spawn(ReplayRequest {
        session: session(60),
        options: ReplayOptions {
            speed: 1.0,
            autoplay: false,
            ..Default::default()
        },
    });
    handle
        .commands
        .blocking_send(FeedCommand::Replay(ReplayControl::SeekToFraction(0.5)))
        .unwrap();

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut saw_reset = false;
    let mut history = Vec::new();
    while Instant::now() < deadline {
        match handle.events.try_recv() {
            Ok(FeedEvent::Reset) => saw_reset = true,
            Ok(FeedEvent::Backfilled(batch)) if saw_reset => {
                history = batch;
                break;
            }
            Ok(_) => {}
            Err(mpsc::error::TryRecvError::Empty) => std::thread::sleep(TICK_PLAYING),
            Err(mpsc::error::TryRecvError::Disconnected) => break,
        }
    }
    assert!(saw_reset, "a seek resets the chart");
    // 60 prints one second apart: half way is 30 of them.
    assert_eq!(history.len(), 30);
    assert_eq!(history[0].side, Side::Buy);
}

#[test]
fn a_burst_of_seeks_rebuilds_the_chart_once() {
    // A dragged seek handle can queue a command per frame; each rebuild
    // re-sends the session's history, so only the last position may be
    // applied. Play/pause/speed are orthogonal and keep their order.
    let controls = [
        ReplayControl::SeekToFraction(0.1),
        ReplayControl::SetSpeed(10.0),
        ReplayControl::SeekToFraction(0.4),
        ReplayControl::Restart,
        ReplayControl::Pause,
        ReplayControl::SeekToFraction(0.9),
    ];
    let (immediate, position) = coalesce(&controls);
    assert_eq!(
        immediate,
        vec![ReplayControl::SetSpeed(10.0), ReplayControl::Pause]
    );
    assert_eq!(position, Some(ReplayControl::SeekToFraction(0.9)));
}

#[test]
fn a_restart_after_a_seek_is_the_position_that_wins() {
    let (immediate, position) =
        coalesce(&[ReplayControl::SeekToFraction(0.8), ReplayControl::Restart]);
    assert!(immediate.is_empty());
    assert_eq!(position, Some(ReplayControl::Restart));
}

#[test]
fn the_status_bar_reads_the_published_speed_and_progress() {
    let link = test_support::detached_link((*session(10)).clone());
    let figures = crate::timing::ReplayFigures::from(&*link.status);
    assert_eq!(figures.speed, link.status.speed());
    assert_eq!(figures.progress, 0.0, "a fresh playhead has played nothing");
    test_support::set_position_ms(&link.status, link.status.end_ms());
    let figures = crate::timing::ReplayFigures::from(&*link.status);
    assert_eq!(figures.progress, 1.0);
}

#[test]
fn speed_changes_reach_the_playhead() {
    let handle = spawn(ReplayRequest {
        session: session(10),
        options: ReplayOptions {
            speed: 1.0,
            autoplay: false,
            ..Default::default()
        },
    });
    let link = handle.replay.clone().expect("replay link");
    handle
        .commands
        .blocking_send(FeedCommand::Replay(ReplayControl::SetSpeed(20.0)))
        .unwrap();

    let deadline = Instant::now() + Duration::from_secs(5);
    while link.status.speed() != 20.0 && Instant::now() < deadline {
        std::thread::sleep(TICK_PLAYING);
    }
    assert_eq!(link.status.speed(), 20.0);
}

#[test]
fn dropping_the_handle_stops_the_worker() {
    let handle = spawn(ReplayRequest {
        session: session(20_000),
        options: ReplayOptions::default(),
    });
    let link = handle.replay.clone().expect("replay link");
    drop(handle);
    // The worker holds the session Arc; once it exits, only the link's
    // clone remains.
    let deadline = Instant::now() + Duration::from_secs(5);
    while Arc::strong_count(&link.session) > 1 && Instant::now() < deadline {
        std::thread::sleep(TICK_PAUSED);
    }
    assert_eq!(Arc::strong_count(&link.session), 1, "worker exited");
}

#[test]
fn a_recording_answers_a_candle_request_with_an_honest_nothing() {
    // The exactly-once contract, at the one provider that can never
    // satisfy the request. A recording holds ticks; the months of context
    // a time pane wants were never captured, and synthesizing them would
    // present data the file does not contain. So the answer is empty — but
    // it *is* an answer, because the pane's loading indicator keys on the
    // reply and silence would spin it forever.
    let mut handle = spawn(ReplayRequest {
        session: session(4),
        options: ReplayOptions {
            speed: 1.0,
            autoplay: false,
            skip_idle_over_ms: None,
        },
    });
    assert!(
        !handle.capabilities.borrow().ohlcv_history,
        "a file has no candles, and says so before anything is asked"
    );

    handle
        .commands
        .blocking_send(FeedCommand::FetchOhlcv {
            interval_ms: crate::OHLCV_BASE_INTERVAL_MS,
            span_ms: crate::TIME_HISTORY_SPAN_MS,
            slice_ms: None,
            before_ms: None,
        })
        .expect("the worker is listening");

    let deadline = Instant::now() + Duration::from_secs(5);
    let reply = loop {
        assert!(
            Instant::now() < deadline,
            "no reply: a pane would hang here"
        );
        match handle.events.try_recv() {
            Ok(FeedEvent::OhlcvHistory {
                interval_ms,
                bars,
                slice,
            }) => {
                // A recording always answers once and for all; the helper
                // would be hiding a second reply if one ever appeared.
                let crate::OhlcvSlice::Last { complete } = slice else {
                    panic!("a recording must answer with a single closing slice");
                };
                break (interval_ms, bars, complete);
            }
            Ok(_) => {}
            Err(mpsc::error::TryRecvError::Empty) => std::thread::sleep(TICK_PAUSED),
            Err(mpsc::error::TryRecvError::Disconnected) => panic!("worker gone"),
        }
    };
    let (interval_ms, bars, complete) = reply;
    assert!(
        complete,
        "a recording holds no candles; that answer is whole, not short"
    );
    assert!(
        bars.is_empty(),
        "nothing was recorded, so nothing is claimed"
    );
    assert_eq!(
        interval_ms,
        crate::OHLCV_BASE_INTERVAL_MS,
        "the interval is tagged even on an empty answer, so a consumer never              has to guess what it would have been resampling"
    );
}
