//! The feed state's own bookkeeping: notices, arrivals, latency, the entry
//! pause's readings, the roll note and a feed that ended.

use std::collections::VecDeque;
use std::path::PathBuf;

use quantick_replay::ParseOptions;
use quantick_sources::recovery::RollOffer;

use super::*;
use crate::session_tests::trade;
use crate::tab::test_support::FakePort;
use quantick_sources::config::ProviderKind;

fn reading(capabilities: FeedCapabilities) -> FeedReading {
    FeedReading {
        capabilities,
        latency: None,
        playback: None,
    }
}

/// A state on a feed that plays nothing, attached at zero.
fn link() -> (FeedState, FakePort) {
    let hooks = FeedHooks::default();
    let state = FeedState::new(None, reading(FeedCapabilities::none()), hooks, 0);
    (state, FakePort::default())
}

/// A state on a feed that plays a two-print recording.
fn replaying() -> FeedState {
    let text = "# symbol=TEST\n# timezone=-03:00\nDate,Time,Price,Volume,Side\n\
                    2026-03-16,10:00:00.000,100,1,B\n\
                    2026-03-16,12:00:00.000,101,1,B\n";
    let path = PathBuf::from("replay/TEST/20260316.csv");
    let session = Session::from_text(&path, text, ParseOptions::default());
    let recording = Some(Arc::new(session.expect("a valid session")));
    let hooks = FeedHooks::default();
    FeedState::new(recording, reading(FeedCapabilities::none()), hooks, 0)
}

fn attach(link: &mut FeedState, now_ms: i64) {
    link.attach(None, reading(FeedCapabilities::none()), now_ms);
}

/// One live print received at `received_at_ms`, stamped `trade_ms` by the
/// venue, in a drain that ended at `drain_end_ms`.
fn observe(link: &mut FeedState, received_at_ms: i64, trade_ms: i64, drain_end_ms: i64) {
    link.observe_live_trade(received_at_ms, &trade(trade_ms));
    link.end_drain(drain_end_ms);
}

#[test]
fn a_live_print_books_its_delay_age_count_and_drain_time() {
    let (mut link, _port) = link();
    observe(&mut link, 1_000, 600, 1_003);
    observe(&mut link, 1_000, 1_200, 1_009);
    assert_eq!(
        link.latest_trade_latency_ms,
        Some(-200),
        "signed, as measured"
    );
    assert_eq!((link.latest_trade_ms, link.live_trades), (Some(1_200), 2));
    let span = link.drain_time.summary().expect("two samples");
    assert_eq!((span.samples, span.p50_ms, span.max_ms), (2, 3, 9));
    attach(&mut link, 2_000);
    assert_eq!(
        link.drain_time.summary(),
        None,
        "a new session, a new window"
    );
}

/// Every live print of one drain records the drain's whole span, once the
/// drain ends; a recording's prints record nothing.
#[test]
fn each_print_of_a_drain_records_from_drain_start_to_drain_end() {
    let (mut link, _port) = link();
    link.observe_live_trade(1_000, &trade(990));
    link.observe_live_trade(1_000, &trade(995));
    assert_eq!(link.drain_time.summary(), None, "the drain has not ended");
    link.end_drain(1_004);
    let span = link.drain_time.summary().expect("two samples");
    assert_eq!((span.samples, span.p50_ms, span.max_ms), (2, 4, 4));
    link.end_drain(1_050);
    assert_eq!(link.drain_time.summary(), Some(span), "nothing new drained");

    let mut replaying = replaying();
    observe(&mut replaying, 1_000, 990, 1_004);
    assert_eq!(replaying.drain_time.summary(), None, "not live intake");
    assert_eq!(replaying.live_trades, 1);
}

/// The readings told once a tick replace the last ones; a playhead moves
/// only the recording a state plays.
#[test]
fn a_told_reading_replaces_the_capabilities_latency_and_playhead() {
    let (mut live, _port) = link();
    let split = FeedLatency {
        arrival_lag_ms: 18_112,
        source_lag_ms: Some(17_980),
        source_lag_peak_ms: Some(18_400),
        transport_lag_ms: Some(132),
        hop: Some("MT5"),
        prints: 64,
    };
    let told = FeedReading {
        capabilities: FeedCapabilities {
            transport: true,
            ..FeedCapabilities::none()
        },
        latency: Some(split),
        playback: Some(Playback {
            position_ms: 42,
            ..Playback::default()
        }),
    };
    assert_eq!(
        live.latency_split(),
        None,
        "nothing told, nothing to report"
    );
    live.tell(told);
    assert!(live.feed_capabilities.transport);
    assert_eq!(live.latency_split(), Some(split));
    let unsplit = FeedReading {
        latency: None,
        ..told
    };
    live.tell(unsplit);
    assert_eq!(
        live.latency_split(),
        None,
        "told none, never a split of zeros"
    );
    live.tell(told);
    assert!(live.replay.is_none(), "a playhead opens no recording");

    let mut replaying = replaying();
    replaying.tell(told);
    let replay = replaying.replay.as_ref().expect("a recording plays");
    assert_eq!(replay.status.position_ms, 42);
    assert_eq!(replaying.latency_split(), None, "a recording has no split");
}

/// The transport's clock reads the recording's timezone, and a held handle
/// reads the time under it while the playhead has not moved.
#[test]
fn the_clock_names_the_held_time_in_the_sessions_own_timezone() {
    let mut replaying = replaying();
    let replay = replaying.replay.as_mut().expect("a recording plays");
    replay.status = Playback {
        position_ms: replay.session.trades[0].timestamp_ms,
        start_ms: replay.session.trades[0].timestamp_ms,
        end_ms: replay.session.trades[1].timestamp_ms,
        ..Playback::default()
    };
    assert_eq!(replay.clock_text(None), "10:00:00", "the playhead, unheld");
    assert_eq!(replay.clock_text(Some(0.5)), "11:00:00");
    assert_eq!(replay.clock_text(Some(1.0)), "12:00:00");
    assert_eq!(replay.clock_text(None), "10:00:00", "holding moved nothing");
}

/// A day joined in front of the recording is counted out of both figures:
/// the session's own day has not started while the playhead stands past it.
#[test]
fn the_day_prints_count_out_a_joined_day() {
    let mut replaying = replaying();
    let replay = replaying.replay.as_mut().expect("a recording plays");
    let mut session = Session::clone(&replay.session);
    session.day_before = Some(quantick_replay::JoinedDay {
        path: PathBuf::from("replay/TEST/20260313.csv"),
        date: quantick_replay::SessionDate::parse("20260313"),
        prints: 1,
    });
    replay.session = Arc::new(session);
    (replay.status.played, replay.status.total) = (1, 2);
    assert_eq!(replay.day_prints(), (0, 1), "the session's own day waits");
    replay.status.played = 2;
    assert_eq!(replay.day_prints(), (1, 1));
}

/// The tape's clock stands on the playhead, and the next print is the one
/// after however many the chart applied; past the end there is none.
#[test]
fn the_tape_clock_reads_the_print_after_the_applied_cursor() {
    let mut replaying = replaying();
    let replay = replaying.replay.as_mut().expect("a recording plays");
    replay.status.position_ms = 7;
    let times: Vec<i64> = (replay.session.trades.iter())
        .map(|t| t.timestamp_ms)
        .collect();
    assert_eq!(replay.clock_after(0), (7, Some(times[0])));
    assert_eq!(replay.clock_after(1), (7, Some(times[1])));
    assert_eq!(replay.clock_after(2), (7, None));
}

/// The pause ages the tape from when prints and book events arrived
/// here: a venue clock hours off moves nothing, a silent wire does.
#[test]
fn the_pause_ages_the_tape_by_local_arrival_not_the_venue_stamp() {
    use quantick_sources::sync::{SyncLimits, SyncReading};
    let (mut link, _port) = link();
    streaming(&mut link);
    link.set_connection(FeedConnectionState::Connected, 999_000);
    let limits = SyncLimits::default();
    let at = |link: &mut FeedState, now| link.sync_at("WINZ26", false, limits, now);
    assert_eq!(at(&mut link, 1_000_000), None, "connected a second ago");
    // A venue stamp three hours behind the local clock.
    observe(&mut link, 1_000_000, 1_000_000 - 10_800_000, 1_000_000);
    assert_eq!(at(&mut link, 1_004_999), None, "an offset clock is not age");
    link.observe_book_arrival(1_004_000);
    assert_eq!(at(&mut link, 1_008_999), None, "the book still arrives");
    let paused = at(&mut link, 1_009_000).expect("five seconds of silence");
    assert_eq!(paused.reading, SyncReading::TapeAge);
    assert_eq!(paused.tape_age_ms, Some(5_000));
}

fn streaming(link: &mut FeedState) {
    link.feed_capabilities = FeedCapabilities {
        transport: true,
        ..FeedCapabilities::none()
    };
}

/// A new session starts its own silence: the old session's arrivals do
/// not keep it fresh, and a connected feed that never streams pauses once
/// the tape-age limit has run from when it connected.
#[test]
fn a_connected_feed_that_never_streams_pauses_after_the_tape_age_limit() {
    use quantick_sources::sync::{SyncLimits, SyncReading};
    let limits = SyncLimits::default();
    let (mut link, _port) = link();
    streaming(&mut link);
    link.set_connection(FeedConnectionState::Connected, 500);
    link.observe_book_arrival(1_000);
    attach(&mut link, 2_000);
    streaming(&mut link);
    link.set_connection(FeedConnectionState::Connected, 3_000);
    let at = |link: &mut FeedState, now| link.sync_at("WINZ26", false, limits, now);
    assert_eq!(
        at(&mut link, 7_999),
        None,
        "the limit runs from the connect"
    );
    let paused = at(&mut link, 8_000).expect("connected and silent");
    assert_eq!(
        (paused.reading, paused.tape_age_ms),
        (SyncReading::TapeAge, Some(5_000))
    );
    link.observe_book_arrival(8_500);
    assert_eq!(at(&mut link, 9_000), None, "the first arrival ends it");
}

/// The link's word for the pause: the chart's offline latch, else the
/// feed's own connect. A book snapshot drained while it connects is no
/// arrival: it neither lifts the pause nor freshens the tape.
#[test]
fn the_pause_reads_the_transport_from_the_feed_and_the_charts_latch() {
    use quantick_sources::sync::{LinkState, SyncLimits};
    let limits = SyncLimits::default();
    let (mut link, _port) = link();
    streaming(&mut link);
    let word = |link: &mut FeedState, offline| {
        (link.sync_at("WINZ26", offline, limits, 10)).map(|paused| paused.link)
    };
    assert_eq!(word(&mut link, false), Some(LinkState::Attempting));
    link.observe_book_arrival(5);
    assert_eq!(
        word(&mut link, false),
        Some(LinkState::Attempting),
        "a snapshot"
    );
    link.set_connection(FeedConnectionState::Connected, 6);
    assert_eq!(word(&mut link, false), None, "connected, nothing old yet");
    let age = link
        .sync_at("WINZ26", false, limits, 5_006)
        .map(|paused| paused.tape_age_ms);
    assert_eq!(age, Some(Some(5_000)), "the snapshot never freshened it");
    assert_eq!(word(&mut link, true), Some(LinkState::Offline));
    link.set_connection(FeedConnectionState::Reconnecting, 8);
    assert_eq!(word(&mut link, false), Some(LinkState::Attempting));
}

fn unlisted(symbol: &str) -> FeedNotice {
    FeedNotice::attention(format!("MetaTrader does not list {symbol}"), "Add it.")
        .with_unlisted(Some(symbol.to_owned()))
}

fn say(link: &mut FeedState, port: &mut FakePort, notice: FeedNotice) {
    port.notices.push_back(notice);
    link.drain_notices_at(port, 1);
}

/// A burst between two frames leaves the latest state, not a queue of
/// cards to page through; a feed that recovers takes its card back down.
#[test]
fn a_burst_of_notices_leaves_the_newest_and_clear_takes_it_down() {
    let (mut link, mut port) = link();
    assert_eq!(link.notice, FeedNotice::Clear, "nothing to report at birth");
    let down = FeedNotice::attention("MetaTrader 5 is not running", "Log in.");
    port.notices = VecDeque::from([FeedNotice::working("starting the bridge"), down.clone()]);
    link.drain_notices_at(&mut port, 1);
    assert_eq!(link.notice, down, "the newest notice wins");
    say(&mut link, &mut port, FeedNotice::Clear);
    assert_eq!(link.notice, FeedNotice::Clear);
}

/// The MetaTrader supervisor and bridge server share one channel: progress
/// or attention after `Connected` is no transport transition, and neither
/// is a measured latency.
#[test]
fn only_connected_and_reconnecting_move_the_transport_state() {
    use FeedConnectionState::{Connected, Connecting, Reconnecting};
    let (mut link, mut port) = link();
    link.latest_trade_latency_ms = Some(42);
    assert_eq!(link.feed_connection, Connecting, "a latency is no connect");
    for (notice, state) in [
        (FeedNotice::Connected, Connected),
        (FeedNotice::working("late supervisor progress"), Connected),
        (
            FeedNotice::attention("late supervisor warning", "None."),
            Connected,
        ),
        (
            FeedNotice::reconnecting("Hyperliquid disconnected"),
            Reconnecting,
        ),
        (FeedNotice::Connected, Connected),
    ] {
        say(&mut link, &mut port, notice.clone());
        assert_eq!(link.feed_connection, state, "after {notice:?}");
    }
    assert_eq!(link.notice, FeedNotice::Clear, "a connect clears the card");
}

/// The budget runs from the transport's own transition, so a supervisor
/// alternating two lines while the transport stays broken cannot keep
/// resetting it — the failure the escalation exists to end.
#[test]
fn alternating_supervisor_lines_cannot_reset_the_reconnect_budget() {
    use quantick_sources::stall::RECONNECT_BUDGET_MS;
    let (mut link, mut port) = link();
    let lost = || FeedNotice::reconnecting("bridge lost - reconnecting");
    port.notices.push_back(lost());
    link.drain_notices_at(&mut port, 0);
    // Two lines, alternating every 2 s, up to the moment the budget runs out.
    for (step, now) in (2_000..=RECONNECT_BUDGET_MS).step_by(2_000).enumerate() {
        let line = if step % 2 == 0 {
            FeedNotice::working("waiting for the bridge")
        } else {
            lost()
        };
        port.notices.push_back(line);
        link.drain_notices_at(&mut port, now);
    }
    assert_eq!(link.connection_since_ms, 0, "no line re-stamped it");
    let stall = link.stall_at(
        &ProviderKind::MetaTrader.manifest().recovery_hint,
        "MT5",
        true,
        None,
        RECONNECT_BUDGET_MS,
    );
    assert!(
        stall.is_some(),
        "the budget runs from the transition, not from the newest sentence"
    );
}

/// The arrival delay is an observation frozen at the print: a quiet market
/// leaves it as measured, however often a status reads it.
#[test]
fn reading_the_arrival_twice_does_not_age_it() {
    let (mut link, _port) = link();
    observe(&mut link, 1_042, 1_000, 1_042);
    assert_eq!(link.trade_arrival_ms(), Some(42));
    assert_eq!(link.trade_arrival_ms(), Some(42), "no print, no new age");
}

#[test]
fn an_unlisted_contract_stays_named_through_retries_and_the_give_up() {
    let (mut link, mut port) = link();
    say(&mut link, &mut port, unlisted("WINV26"));
    link.auto_roll
        .set_offer(Some(offer("WINV26", Ok("WINZ26"))));
    assert_eq!(link.quick_action(), NoticeAction::Roll("WINZ26".to_owned()));

    say(
        &mut link,
        &mut port,
        FeedNotice::working("starting the MetaTrader bridge"),
    );
    say(
        &mut link,
        &mut port,
        FeedNotice::reconnecting("MetaTrader 5 disconnected"),
    );
    say(&mut link, &mut port, FeedNotice::Clear);
    assert_eq!(link.notice, unlisted("WINV26"), "a retry says nothing new");
    assert_eq!(link.feed_connection, FeedConnectionState::Reconnecting);

    // The bridge's give-up names the contract its last attempt reported.
    say(
        &mut link,
        &mut port,
        FeedNotice::attention("the MetaTrader bridge would not stay running", "Fix it.")
            .with_unlisted(Some("WINV26".to_owned())),
    );
    assert_eq!(link.notice.unlisted_symbol(), Some("WINV26"));
    assert_eq!(link.roll_offer(), Some(Ok("WINZ26")));
    assert_eq!(link.roll_note(), Some(RollNote::To("WINZ26")));

    say(&mut link, &mut port, FeedNotice::Connected);
    assert_eq!(
        link.notice,
        FeedNotice::Clear,
        "a session that connects ends it"
    );
    assert_eq!(link.roll_offer(), None);
    assert_eq!(link.quick_action(), NoticeAction::Reconnect);
}

fn offer(from: &str, to: Result<&str, &'static str>) -> RollOffer {
    RollOffer {
        from: from.to_owned(),
        to: to.map(str::to_owned),
    }
}

/// SELECT_FAILED proves the contract is listed: it takes the unlisted
/// contract, its roll and the licence's target away, whatever clears later.
#[test]
fn any_other_attention_drops_the_unlisted_contract_and_its_roll() {
    let (mut link, mut port) = link();
    link.arm_auto_roll("WINV26");
    say(&mut link, &mut port, unlisted("WINV26"));
    link.auto_roll.set_offer(Some(offer(
        "WINV26",
        Err("Finish the drawing gesture first"),
    )));
    assert_eq!(link.notice.unlisted_symbol(), Some("WINV26"));
    for other in [
        FeedNotice::attention("MetaTrader would not open WINV26", "Retry."),
        FeedNotice::attention("MetaTrader 5 is not running", "Start it."),
    ] {
        say(&mut link, &mut port, unlisted("WINV26"));
        say(&mut link, &mut port, other.clone());
        assert_eq!(link.notice, other);
        // The refusal clears: the next settle finds the roll again.
        link.auto_roll
            .set_offer(Some(offer("WINV26", Ok("WINZ26"))));
        assert_eq!(
            link.notice.unlisted_symbol(),
            None,
            "no contract to roll from"
        );
        assert_eq!(link.roll_offer(), None, "no roll_to");
        assert_eq!(link.quick_action(), NoticeAction::Reconnect);
        say(&mut link, &mut port, FeedNotice::Clear);
        assert_eq!(link.notice, FeedNotice::Clear, "nothing holds it any more");
    }
}

/// An import that adopts a tab whose feed already connected or streamed
/// does not license it to roll itself; a fresh restored tab is licensed.
#[test]
fn a_link_that_streamed_is_not_armed() {
    let (mut fresh, _port) = link();
    fresh.arm_auto_roll("WINV26");
    assert!(fresh.auto_roll.armed_for("WINV26"));

    let (mut live, mut port) = link();
    say(&mut live, &mut port, FeedNotice::Connected);
    say(
        &mut live,
        &mut port,
        FeedNotice::reconnecting("MetaTrader 5 disconnected"),
    );
    live.arm_auto_roll("WINV26");
    assert!(!live.auto_roll.is_armed(), "it connected once");

    let (mut streaming, _port) = link();
    streaming.live_trades = 1;
    streaming.arm_auto_roll("WINV26");
    assert!(!streaming.auto_roll.is_armed(), "it streamed");
}

/// A restored tab armed before its feed spoke: the connect proves the
/// contract listed, so a later report offers the roll and waits for a hand.
#[test]
fn a_connect_disarms_a_restored_tab() {
    let (mut link, mut port) = link();
    link.arm_auto_roll("WINV26");
    say(&mut link, &mut port, FeedNotice::Connected);
    assert!(!link.auto_roll.is_armed());
}

#[test]
fn an_offer_about_another_contract_is_not_offered() {
    let (mut link, mut port) = link();
    say(&mut link, &mut port, unlisted("WINV26"));
    link.auto_roll
        .set_offer(Some(offer("WINQ26", Ok("WINV26"))));
    assert_eq!(link.roll_offer(), None);
    link.auto_roll.set_offer(Some(offer(
        "WINV26",
        Err("Finish the drawing gesture first"),
    )));
    assert_eq!(
        link.roll_note(),
        Some(RollNote::Refused("Finish the drawing gesture first"))
    );
    assert_eq!(link.quick_action(), NoticeAction::Reconnect);
}

fn rolled_note() -> Option<Rolled> {
    Some(Rolled {
        from: "WINV26".to_owned(),
        to: "WINZ26".to_owned(),
    })
}

/// A link that just rolled WINV26 to WINZ26, speaking for the new feed.
fn rolled_link() -> (FeedState, FakePort) {
    let (mut link, _old) = link();
    link.auto_roll.rolling("WINV26", "WINZ26", true);
    attach(&mut link, 5);
    assert_eq!(link.notice, FeedNotice::Clear, "the new feed starts clean");
    assert_eq!(link.rolled, rolled_note());
    (link, FakePort::default())
}

/// The note and the notice are two slots: every notice the new feed
/// says reaches the notice, before and after its connect, and none of
/// them takes the note away.
#[test]
fn a_roll_note_stands_beside_every_notice() {
    let (mut link, mut port) = rolled_link();
    for notice in [
        FeedNotice::working("waiting for a MetaTrader bridge on 127.0.0.1:5555"),
        FeedNotice::working("waiting for the MetaTrader bridge to connect"),
        FeedNotice::Clear,
        FeedNotice::Connected,
        FeedNotice::working("loading WINZ26 history"),
        FeedNotice::reconnecting("MetaTrader 5 disconnected"),
        FeedNotice::attention("MetaTrader is not running", "Start it."),
        FeedNotice::Clear,
    ] {
        say(&mut link, &mut port, notice.clone());
        let shown = match notice {
            FeedNotice::Connected => FeedNotice::Clear,
            other => other,
        };
        assert_eq!(link.notice, shown, "the notice says what the feed said");
        assert_eq!(link.rolled, rolled_note(), "the note stands");
    }
    assert_eq!(
        link.rolled.as_ref().map(Rolled::sentence).as_deref(),
        Some("WINV26 is no longer listed; rolled to WINZ26")
    );
    assert_eq!(link.notice.unlisted_symbol(), None, "the note is no report");
}

/// The next attach — a switch, a reconnect, a reload — takes the note
/// away; the attach after another roll explains that one.
#[test]
fn the_next_attach_replaces_the_roll_note() {
    let (mut link, _port) = rolled_link();
    attach(&mut link, 7);
    assert_eq!(link.rolled, None, "an attach that rolled nothing is clean");

    link.auto_roll.rolling("WINZ26", "WING27", true);
    attach(&mut link, 9);
    assert_eq!(
        link.rolled,
        Some(Rolled {
            from: "WINZ26".to_owned(),
            to: "WING27".to_owned(),
        })
    );
}

fn ended() -> FeedNotice {
    FeedNotice::attention(FEED_ENDED_HEADLINE, FEED_ENDED_NEXT_STEP)
}

#[test]
fn a_closed_event_channel_reports_the_feed_ended_once_per_session() {
    let (mut link, mut port) = link();
    port.events.push_back(FeedEvent::Reset);
    port.events_closed = true;
    assert!(
        matches!(link.next_event(&mut port, "WINZ26"), Some(FeedEvent::Reset)),
        "what was queued before the end still arrives"
    );
    assert_eq!(link.notice, FeedNotice::Clear, "not ended while one waits");
    assert!(link.next_event(&mut port, "WINZ26").is_none());
    assert_eq!(link.notice, ended());
    say(&mut link, &mut port, FeedNotice::Connected);
    assert_eq!(link.notice, ended(), "a notice queued before the end");
    assert_eq!(link.feed_connection, FeedConnectionState::Connecting);
    link.notice = FeedNotice::Clear;
    assert!(link.next_event(&mut port, "WINZ26").is_none());
    assert_eq!(
        link.notice,
        FeedNotice::Clear,
        "reported once, not per frame"
    );
    attach(&mut link, 1);
    assert!(link.next_event(&mut port, "WINZ26").is_none());
    assert_eq!(
        link.notice,
        ended(),
        "a new session that ends reports again"
    );
}

#[test]
fn a_provider_attention_outranks_the_feed_ended_notice() {
    let (mut before, mut port) = closed();
    say(&mut before, &mut port, unlisted("WINZ26"));
    assert!(before.next_event(&mut port, "WINZ26").is_none());
    assert_eq!(before.notice, unlisted("WINZ26"), "raised before the end");
    let (mut after, mut port) = closed();
    assert!(after.next_event(&mut port, "WINZ26").is_none());
    say(&mut after, &mut port, unlisted("WINZ26"));
    assert_eq!(after.notice, unlisted("WINZ26"), "queued before the end");
}

/// A state on a feed whose event channel is already closed.
fn closed() -> (FeedState, FakePort) {
    let (state, mut port) = link();
    port.events_closed = true;
    (state, port)
}

/// An ended live feed no longer says it is connected, and a new session
/// starts clean. A recording has no connection to end. What pauses new
/// entries is judged as before the end.
#[test]
fn an_ended_feed_is_not_connected() {
    for (name, mut link, word) in [
        ("live", link().0, "ended"),
        ("recording", replaying(), "connected"),
    ] {
        let mut port = FakePort::default();
        link.feed_capabilities.transport = true;
        link.set_connection(FeedConnectionState::Connected, 1);
        assert!(link.next_event(&mut port, "WINZ26").is_none());
        assert_eq!(link.connection_word(), "connected", "{name}: quiet");
        let limits = SyncLimits::default();
        let paused = |link: &mut FeedState| {
            [2, 600_000].map(|now| link.sync_at("WINZ26", false, limits, now).is_some())
        };
        let before = paused(&mut link);
        port.events_closed = true;
        assert!(link.next_event(&mut port, "WINZ26").is_none());
        assert_eq!(link.connection_word(), word, "{name}");
        assert_eq!(link.connected(), word == "connected", "{name}");
        assert_eq!(paused(&mut link), before, "{name}: the entry pause");
        attach(&mut link, 2);
        assert_eq!(link.connection_word(), "connecting", "{name}: attached");
    }
}

/// A quiet feed is no ended one, however many ticks find it quiet.
#[test]
fn a_quiet_feed_reports_nothing() {
    let (mut link, mut port) = link();
    for _ in 0..3 {
        assert!(link.next_event(&mut port, "WINZ26").is_none());
    }
    assert_eq!(link.notice, FeedNotice::Clear);
}

/// The tape's age is the newer of the trade stream and the book, as of the
/// time told; nothing has no age, and a recording is never stale.
#[test]
fn the_tape_ages_from_the_newer_of_the_trades_and_the_book() {
    let (mut link, _port) = link();
    assert_eq!(link.tape_age_at(None, 5_000), None, "nothing arrived yet");
    assert_eq!(link.tape_age_at(Some(4_000), 5_000), Some(1_000));
    observe(&mut link, 4_500, 4_200, 4_500);
    assert_eq!(link.tape_age_at(Some(4_000), 5_000), Some(800));
    assert_eq!(link.tape_age_at(Some(4_900), 5_000), Some(100));
    assert_eq!(
        link.tape_age_at(Some(6_000), 5_000),
        Some(0),
        "never negative"
    );
    assert_eq!(replaying().tape_age_at(Some(4_000), 5_000), None);
}

/// A first connection that never lands stalls once its budget has run from
/// the attach; a source with no transport has nothing to recover, and a
/// stall the hook forces is reported whatever the feed says.
#[test]
fn a_feed_that_never_connects_stalls_and_a_forced_stall_wins() {
    use quantick_sources::stall::FIRST_CONNECT_BUDGET_MS;
    let (link, _port) = link();
    let at = |link: &FeedState, transport, now| {
        link.stall_at(
            &ProviderKind::MetaTrader.manifest().recovery_hint,
            "MT5",
            transport,
            None,
            now,
        )
    };
    assert!(at(&link, true, 1).is_none(), "just attached");
    assert!(at(&link, true, FIRST_CONNECT_BUDGET_MS).is_some());
    assert!(
        at(&link, false, FIRST_CONNECT_BUDGET_MS).is_none(),
        "no transport"
    );
    let hooks = FeedHooks {
        forced_stall: Some(ForcedStall::Reconnect),
        ..FeedHooks::default()
    };
    let forced = FeedState::new(None, reading(FeedCapabilities::none()), hooks, 0);
    assert!(
        at(&forced, true, 1).is_some(),
        "the hook overrides the judgement"
    );
}

/// Every feed session the state takes over advances the generation
/// `feed.status` reports by exactly one: what lets a client that lost the
/// answer to `feed.reconnect` or `feed.reload` see whether a new session
/// was taken.
#[test]
fn the_feed_generation_advances_by_one_on_every_attach() {
    let (mut link, _port) = link();
    let opened = link.feed_generation();
    for respawn in 1..=2 {
        attach(&mut link, respawn * 1_000);
        assert_eq!(
            link.feed_generation(),
            opened + respawn as u64,
            "attach {respawn}"
        );
    }
}
