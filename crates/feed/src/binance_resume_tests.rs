//! A chart kept through Reconnect: what was traded while the feed was away is
//! on the chart or marked, in the built-in feed and in the plugin.
//!
//! The chart's side is [`TimelineSeams`], the owner of that rule; the new
//! session is each feed's own opening over the recorded venue.

use quantick_sources::seams::TimelineSeams;

use super::*;

/// The oldest print of the recorded opening.
const OPENING_FROM_MS: i64 = 1_700_000_000_000;

/// What a chart that ended at `held_ms` gets: the prints it keeps and the
/// stretches it marks.
fn on_the_chart(held_ms: i64, events: &[FeedEvent]) -> (Vec<i64>, Vec<(i64, i64)>) {
    let mut seams = TimelineSeams::default();
    seams.arm(Some(held_ms));
    let mut kept = Vec::new();
    for event in events {
        let trades = match event {
            FeedEvent::Backfilled(trades)
            | FeedEvent::Refilled(trades)
            | FeedEvent::LiveBatch(trades) => trades.as_slice(),
            FeedEvent::Live(trade) => std::slice::from_ref(trade),
            FeedEvent::Continuity(continuity) => {
                if let Some(gap) = continuity.gap {
                    seams.retain(gap, "test", "test");
                }
                continue;
            }
            _ => continue,
        };
        let fresh = if seams.armed() {
            seams.resume(trades, "test", "test")
        } else {
            trades
        };
        kept.extend(fresh.iter().map(|trade| trade.timestamp_ms));
    }
    let marked = seams.gaps().iter().map(|g| (g.from_ms, g.to_ms)).collect();
    (kept, marked)
}

fn seam(held_ms: i64) -> FeedCommand {
    FeedCommand::ResumeAfter(quantick_sources::seams::ResumeSeam {
        last_ms: held_ms,
        held_at_last: 1,
        last_id: None,
        oldest_ms: held_ms - 60_000,
        oldest_id: None,
    })
}

async fn resumed_built_in(held_ms: i64) -> (Vec<i64>, Vec<(i64, i64)>) {
    let (rest, ws) = venue(script("tape")).await;
    let mut old = built_in(BinanceMarket::Spot, "BTCUSDT", &rest, &ws);
    old.commands.send(seam(held_ms)).await.ok().unwrap();
    let events = collect(&mut old.events).await;
    old.task.abort();
    on_the_chart(held_ms, &events)
}

async fn resumed_plugin(held_ms: i64) -> (Vec<i64>, Vec<(i64, i64)>) {
    let (hub, _asked) = recorded_plugin(lines("tape", "BTCUSDT"), Vec::new(), Vec::new()).await;
    let mut plugin = crate::plugin::spawn_with_hub("BTCUSDT", &hub);
    plugin.commands.send(seam(held_ms)).await.ok().unwrap();
    on_the_chart(held_ms, &collect(&mut plugin.events).await)
}

/// The recorded tape's own hole, three prints between the second and third
/// connection.
const TAPE_HOLE: (i64, i64) = (OPENING_FROM_MS + 5_000, OPENING_FROM_MS + 9_000);

#[tokio::test]
async fn an_opening_that_reaches_the_held_print_recovers_what_was_missed() {
    let held = OPENING_FROM_MS + 1_000;
    let kept: Vec<i64> = [2, 3, 4, 5, 9].map(|s| OPENING_FROM_MS + s * 1_000).into();
    let expected = (kept, vec![TAPE_HOLE]);
    assert_eq!(resumed_built_in(held).await, expected);
    assert_eq!(resumed_plugin(held).await, expected);
}

#[tokio::test]
async fn a_long_hole_before_the_opening_is_marked() {
    let held = OPENING_FROM_MS - 8_000;
    for (_, marked) in [resumed_built_in(held).await, resumed_plugin(held).await] {
        assert_eq!(marked, [(held, OPENING_FROM_MS), TAPE_HOLE]);
    }
}

/// The opening is the venue's newest prints, so one that starts past the held
/// print has lost what traded between. The chart marks a stretch itself only
/// from `MIN_MARKED_GAP_MS`: the plugin path marks a shorter one too, the
/// built-in feed still joins it.
#[tokio::test]
async fn a_short_hole_before_the_opening_is_marked_for_a_plugin() {
    let held = OPENING_FROM_MS - 1_000;
    assert_eq!(resumed_built_in(held).await.1, [TAPE_HOLE]);
    let marked = resumed_plugin(held).await.1;
    assert_eq!(marked, [(held, OPENING_FROM_MS), TAPE_HOLE]);
}

/// The plugin's opening read failed: an empty backfill, then live prints. The
/// built-in feed reads by id from the held print here
/// (`a_kept_chart_without_an_opening_fills_or_marks_what_it_missed`); a plugin
/// is not told what the chart holds, so the hole is marked.
#[tokio::test]
async fn a_failed_plugin_opening_marks_a_short_hole() {
    let held = OPENING_FROM_MS - 1_000;
    let frames = [
        json!({"type": "tape_backfill", "symbol": "BTCUSDT", "trades": [], "complete": true}),
        json!({"type": "trade", "symbol": "BTCUSDT", "trade": {"timestamp_ms": OPENING_FROM_MS,
            "price": "60000.00", "quantity": "1", "side": "buy"}}),
    ];
    let frames = frames.iter().map(Value::to_string).collect();
    let (hub, _asked) = recorded_plugin(frames, Vec::new(), Vec::new()).await;
    let mut plugin = crate::plugin::spawn_with_hub("BTCUSDT", &hub);
    plugin.commands.send(seam(held)).await.ok().unwrap();
    let (kept, marked) = on_the_chart(held, &collect(&mut plugin.events).await);
    let hole = vec![(held, OPENING_FROM_MS)];
    assert_eq!((kept, marked), (vec![OPENING_FROM_MS], hole));
}
