//! The trading lock over a workspace that plays recordings beside a live tab:
//! the live day's files are what they are with no recording open, to the byte,
//! and a pause in a recording lasts its minutes of market time at any speed.

use quantick_engine::{Side, Trade};
use quantick_paper::PaperAccount;
use quantick_paper::report::SessionSource;
use quantick_paper::trading_lock::{LockRules, RouteAsset};
use quantick_replay::clock::{PlaybackConfig, Playhead};
use quantick_sources::feed_event::FeedEvent;
use quantick_trading::OrderIntent;
use rust_decimal::Decimal;

use super::*;

const MINUTE: i64 = 60_000;
/// The live morning, and the recordings' months before it.
const LIVE_MS: i64 = 1_798_460_000_000;
const RECORDED_MS: i64 = LIVE_MS - 200 * 1_440 * MINUTE;

fn print(at: i64, price: i64) -> Trade {
    Trade {
        agg_id: u64::try_from(at).expect("after 1970"),
        timestamp_ms: at,
        price: Decimal::from(price),
        quantity: Decimal::ONE,
        side: Side::Buy,
    }
}

/// A workspace under a pause of 15 minutes after two losses and a daily limit
/// of 100, on one live tab and `recordings` others.
fn desk_with(recordings: usize) -> Desk {
    crate::metrics::pin_wall_clock(Some(LIVE_MS));
    let mut desk = Desk::new();
    let mut rules = LockRules::default();
    rules.pause.enabled = true;
    rules.pause.minutes = 15;
    rules.daily_loss.enabled = true;
    rules.daily_loss.limit_points = Decimal::from(100);
    rules.daily_loss.contract_margin_points = Decimal::ONE;
    rules.daily_loss.final_contract_points = Decimal::ONE;
    desk.runtime.lock.handle.set_rules(rules).expect("valid");
    for n in 0..recordings {
        let plan = desk.runtime.tabs.plan_open();
        let mut tab = tab_in(&desk.dir, &format!("recording-{n}"), 20 + 10 * n as u64);
        let account: &mut PaperAccount = tab.paper.account_mut().borrow_mut();
        account.set_session_source(SessionSource::Replay);
        desk.runtime.tabs.append(plan, tab);
    }
    desk.runtime.drain_tabs(&test_config());
    desk
}

fn account(desk: &mut Desk, tab: usize) -> &mut PaperAccount {
    let tab = desk.runtime.tabs.runtime_mut(tab);
    tab.paper.account_mut().borrow_mut()
}

/// `trades` reach the tab, in one drain of the whole workspace.
fn play(desk: &mut Desk, tab: usize, trades: Vec<Trade>) {
    let tab = desk.runtime.tabs.runtime_mut(tab);
    tab.port.events.push_back(FeedEvent::LiveBatch(trades));
    desk.runtime.drain_tabs(&test_config());
}

fn buy(desk: &mut Desk, tab: usize) -> bool {
    let one = OrderIntent::market(Side::Buy, Decimal::ONE);
    account(desk, tab).try_place_intent(one).is_ok()
}

/// A round trip that loses 10 points, over by two seconds past `at`.
fn lose(desk: &mut Desk, tab: usize, at: i64) {
    play(desk, tab, vec![print(at, 1000)]);
    assert!(buy(desk, tab));
    play(
        desk,
        tab,
        vec![print(at + 500, 1000), print(at + 1_000, 990)],
    );
    account(desk, tab).flatten();
    play(desk, tab, vec![print(at + 2_000, 990)]);
}

/// The lock's files as they stand.
fn files(desk: &Desk) -> BTreeMap<String, Vec<u8>> {
    let kept = std::fs::read_dir(desk.dir.path()).expect("the scratch folder");
    let kept = kept.map(|entry| entry.expect("a file").path());
    kept.filter(|path| path.is_file())
        .map(|path| {
            let name = path.file_name().expect("named").to_string_lossy();
            (name.into_owned(), std::fs::read(&path).expect("reads"))
        })
        .filter(|(name, _)| name.starts_with("trading-lock"))
        .collect()
}

/// The lock's files after each minute of one live morning, `recordings` played
/// and tripped beside it.
fn morning(recordings: usize) -> Vec<BTreeMap<String, Vec<u8>>> {
    let mut desk = desk_with(recordings);
    let mut seen = vec![files(&desk)];
    for minute in 1..30 {
        let now = LIVE_MS + minute * MINUTE;
        crate::metrics::pin_wall_clock(Some(now));
        let recorded = RECORDED_MS + minute * MINUTE;
        match minute {
            // Paused there before anything happened on the live day.
            2 | 3 => (1..=recordings).for_each(|tab| lose(&mut desk, tab, recorded)),
            5 | 9 => lose(&mut desk, 0, now),
            // Live entries are paused now; the recording jumps back, free.
            12 if recordings > 0 => {
                let tab = desk.runtime.tabs.runtime_mut(1);
                let back = vec![print(RECORDED_MS, 1000)];
                tab.port.events.push_back(FeedEvent::Reset);
                tab.port.events.push_back(FeedEvent::Backfilled(back));
                desk.runtime.drain_tabs(&test_config());
                assert!(!buy(&mut desk, 0), "the live pause runs");
                assert!(buy(&mut desk, 1), "a day of its own, started again");
                assert!(!buy(&mut desk, 2), "the other recording's pause runs");
            }
            // And one is locked by hand.
            15 if recordings > 0 => {
                let account = account(&mut desk, 2);
                let RouteAsset { route, asset } = account.lock_at();
                let lock = account.trading_lock().expect("one").clone();
                lock.lock_now(RouteAsset { route, asset }).expect("told");
            }
            _ => {
                let _ = desk.runtime.drain_tabs(&test_config());
            }
        }
        seen.push(files(&desk));
    }
    assert!(buy(&mut desk, 0), "the live pause is over");
    desk.runtime.lock.save_at_exit();
    seen.push(files(&desk));
    seen
}

#[test]
fn recordings_leave_the_live_days_files_as_they_are_to_the_byte() {
    let alone = morning(0);
    let last = alone.last().expect("a morning");
    assert!(last.contains_key(DAY_FILE) && last.contains_key(RECORD_FILE));
    assert_ne!(alone.first(), Some(last), "the live losses were saved");
    for (minute, (alone, beside)) in alone.iter().zip(morning(2)).enumerate() {
        assert!(*alone == beside, "minute {minute}: {:?}", beside.keys());
    }
}

#[test]
fn a_pause_lasts_fifteen_market_minutes_at_any_speed() {
    // One print a second for half an hour.
    let tape: Vec<Trade> = (0..1_800)
        .map(|second| print(RECORDED_MS + second * 1_000, 990))
        .collect();
    let paused_at = RECORDED_MS + 62_000;
    for speed in [1.0, 10.0, 50.0] {
        let mut desk = desk_with(1);
        lose(&mut desk, 1, RECORDED_MS);
        lose(&mut desk, 1, RECORDED_MS + MINUTE);
        let mut playhead = Playhead::new(
            &tape,
            PlaybackConfig {
                speed,
                ..PlaybackConfig::default()
            },
        );
        let _ = playhead.seek_to(&tape, paused_at);
        let mut wall = LIVE_MS;
        let mut tick = |desk: &mut Desk, playhead: &mut Playhead, ms: i64| {
            wall += ms;
            crate::metrics::pin_wall_clock(Some(wall));
            let batch = playhead.advance(&tape, ms as f64);
            play(desk, 1, tape[batch.range()].to_vec());
        };
        // Stopped, no wait shortens it.
        for _ in 0..30 {
            tick(&mut desk, &mut playhead, MINUTE);
        }
        assert!(!buy(&mut desk, 1), "{speed}x: stopped");
        playhead.play();
        while !buy(&mut desk, 1) {
            assert!(!playhead.is_finished(), "{speed}x: it never ended");
            tick(&mut desk, &mut playhead, 100);
        }
        let lasted = playhead.position_ms() - paused_at;
        // A frame's prints arrive together: at 50x a frame is five seconds.
        let frame = (100.0 * speed) as i64 + 1_000;
        let due = 15 * MINUTE;
        assert!((due..due + frame).contains(&lasted), "{speed}x: {lasted}");
    }
}

/// A yes while a recording plays: that recording's day alone, by market time.
#[test]
#[cfg_attr(windows, ignore = "there the script tests run after this")]
fn probe_a_yes_in_a_recording_stays_in_it_for_its_market_minutes() {
    use quantick_paper::plugin_api::notices::Reply;
    let _healthy = super::lock_count_tests::healthy();
    let mut desk = desk_with(2);
    let file = desk.dir.join(quantick_stores::watched_locks::FILE);
    super::lock_count_tests::timed_by(&mut desk, super::lock_count_tests::patient, &file);
    let source = r#"lock("Asks", {}, () => ({ warn: "careful", question: { id: "pause",
        text: "Pause?", seconds: 10, yes: "Pause", no: "No", onYes: { pause: 15 } } }));"#;
    let locks = &mut desk.runtime.watched_locks;
    locks.watch("asks.js", source, false).expect("a lock");
    locks.count("asks.js", true, false).expect("it counts");
    let at = |minute: i64| RECORDED_MS + minute * MINUTE;
    play(&mut desk, 0, vec![print(LIVE_MS, 1000)]);
    play(&mut desk, 1, vec![print(at(0), 1000)]);
    play(&mut desk, 2, vec![print(at(0), 1000)]);
    assert!(buy(&mut desk, 1), "a warning lets it go");
    let tab = desk.runtime.tabs.runtime_mut(1);
    let now = tab.core.now;
    tab.paper.settle_lock_words(now.at, now.wall_ms, true);
    (tab.paper.answer_lock_question("pause", Reply::Yes)).expect("it stands");
    // The wall clock runs on while the recording is stopped.
    crate::metrics::pin_wall_clock(Some(LIVE_MS + 60 * MINUTE));
    let _ = desk.runtime.drain_tabs(&test_config());
    assert!(!buy(&mut desk, 1), "stopped, it stays paused");
    assert!(buy(&mut desk, 0), "the live day is free");
    assert!(buy(&mut desk, 2), "the other recording is free");
    play(&mut desk, 1, vec![print(at(14), 1000)]);
    assert!(!buy(&mut desk, 1), "14 minutes on");
    play(&mut desk, 1, vec![print(at(16), 1000)]);
    assert!(buy(&mut desk, 1), "16 minutes on");
}
