//! A reconnect refill charted through the real tab: the hole must read as
//! one continuous load of the same tape, never as a second backfill.

use super::*;

const NOW_MS: i64 = 90_000;

fn tape(ids: std::ops::RangeInclusive<u64>) -> Vec<quantick_engine::Trade> {
    ids.map(trade).collect()
}

fn drain(app: &mut QuantickApp) {
    let tab_id = app.runtime.tabs.active_id();
    app.active_tab_mut().core.now.wall_ms = NOW_MS;
    app.active_tab_mut().drain_feed(tab_id);
}

/// Finding (review round 2, B2): a refill left the tape's newest print
/// where the chart stopped, so with no live print yet the stall readout
/// called the feed silent for the length of the hole and offered Reload,
/// and a second Reconnect resumed from before the hole.
#[test]
fn a_refill_moves_the_tape_to_its_last_print() {
    let (mut app, _notices, (events, _book)) = test_app_with_notices();
    events
        .blocking_send(FeedEvent::LiveBatch(tape(1..=100)))
        .unwrap();
    drain(&mut app);

    let (events, _commands) = respawn_onto_fresh_feed(&mut app, Recovery::Reconnect);
    events
        .blocking_send(FeedEvent::Refilled(tape(101..=200)))
        .unwrap();
    drain(&mut app);

    let last_ms = trade(200).timestamp_ms;
    let tab = app.active_tab();
    assert_eq!(tab.link.latest_trade_ms, Some(last_ms));
    assert_eq!(tab.tape_age_at(last_ms + 1_000), Some(1_000));

    let _feed = respawn_onto_fresh_feed(&mut app, Recovery::Reconnect);
    assert_eq!(
        app.active_tab().link.seams.floor(),
        Some(last_ms),
        "the next reconnect resumes after the refilled prints"
    );
}

/// Finding (review round 2, B3): refilled prints never reached the
/// order-flow layer, so FLOW was blank across a refilled hole while one
/// continuous load of the same tape drew it.
#[test]
fn the_flow_layer_across_a_refilled_hole_matches_a_continuous_load() {
    let whole = tape(1..=300);
    let flow = |app: &mut QuantickApp| {
        let tape = app.active_tab_mut().tape_mut();
        tape.flush_for_test();
        let health = tape.health();
        (health.aggression_count, health.tape_age)
    };
    let bars = |app: &QuantickApp| app.active_tab().flow_pane.series.state.bars().to_vec();

    let (mut continuous, _notices, (events, _book)) = test_app_with_notices();
    events
        .blocking_send(FeedEvent::LiveBatch(whole.clone()))
        .unwrap();
    drain(&mut continuous);

    let (mut refilled, _notices, (events, _book)) = test_app_with_notices();
    events
        .blocking_send(FeedEvent::LiveBatch(whole[..100].to_vec()))
        .unwrap();
    drain(&mut refilled);
    let (events, _commands) = respawn_onto_fresh_feed(&mut refilled, Recovery::Reconnect);
    events
        .blocking_send(FeedEvent::Refilled(whole[100..250].to_vec()))
        .unwrap();
    events
        .blocking_send(FeedEvent::LiveBatch(whole[250..].to_vec()))
        .unwrap();
    drain(&mut refilled);

    let expected = flow(&mut continuous);
    assert!(expected.0 > 0, "the test chart draws the FLOW layer");
    assert_eq!(flow(&mut refilled), expected, "FLOW across the hole");
    assert_eq!(bars(&refilled), bars(&continuous), "the bars too");
}
