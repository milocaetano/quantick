use quantick_plugin_protocol::{PluginToHostMsg, PluginTradeSide, PluginTradeWire};
use rust_decimal::Decimal;

use super::{MAX_BACKFILL_FRAME_BYTES, backfill_frames, backfill_frames_within};

/// The host's NDJSON line limit (`quantick_feed_plugin::MAX_LINE_BYTES`).
const HOST_LINE_LIMIT: usize = 4 * 1024 * 1024;

/// `count` prints, three to a millisecond, as a busy session's tape looks.
fn tape(count: usize) -> Vec<PluginTradeWire> {
    (0..count)
        .map(|i| PluginTradeWire {
            timestamp_ms: 1_766_000_000_000 + (i / 3) as i64,
            price: Decimal::new(131_500 + (i % 40) as i64 * 5, 0),
            quantity: Decimal::from(1 + i % 7),
            side: if i % 2 == 0 {
                PluginTradeSide::Buy
            } else {
                PluginTradeSide::Sell
            },
            trade_id: Some(format!("{i}")),
            deal_count: Some(i as u64),
        })
        .collect()
}

/// Each frame as the host reads it: `(line bytes, prints, complete)`.
fn decoded(frames: &[PluginToHostMsg]) -> Vec<(usize, Vec<PluginTradeWire>, bool)> {
    frames
        .iter()
        .map(|frame| {
            let line = serde_json::to_string(frame).expect("serialise frame");
            match serde_json::from_str(&line).expect("decode frame") {
                PluginToHostMsg::TapeBackfill {
                    symbol,
                    trades,
                    complete,
                } => {
                    assert_eq!(symbol, "WING27");
                    (line.len() + 1, trades, complete)
                }
                other => panic!("expected tape_backfill, got {other:?}"),
            }
        })
        .collect()
}

#[test]
fn a_whole_day_streams_in_frames_under_the_host_limit_and_reassembles_in_order() {
    let day = tape(200_000);
    let frames = decoded(&backfill_frames("WING27", day.clone()));

    assert!(frames.len() > 1, "a 200k-print day spans several frames");
    for (index, (bytes, trades, complete)) in frames.iter().enumerate() {
        assert!(*bytes < HOST_LINE_LIMIT, "frame {index} is {bytes} bytes");
        assert!(
            *bytes <= MAX_BACKFILL_FRAME_BYTES + 64 * 1024,
            "frame {index} closes near the budget, at {bytes} bytes"
        );
        assert!(!trades.is_empty(), "frame {index} carries prints");
        assert_eq!(
            *complete,
            index == frames.len() - 1,
            "frame {index} complete"
        );
    }
    for (index, pair) in frames.windows(2).enumerate() {
        let (newest, next) = (pair[0].1.last(), pair[1].1.first());
        assert!(
            newest.map(|t| t.timestamp_ms) < next.map(|t| t.timestamp_ms),
            "frames {index} and {} split a millisecond",
            index + 1
        );
    }
    let joined: Vec<_> = frames.into_iter().flat_map(|(_, t, _)| t).collect();
    assert_eq!(joined, day, "every print, once, in order");
}

#[test]
fn an_empty_tape_is_one_empty_complete_frame() {
    let frames = decoded(&backfill_frames("WING27", Vec::new()));
    assert_eq!(frames.len(), 1);
    assert!(frames[0].1.is_empty());
    assert!(frames[0].2, "the only frame is complete");
}

#[test]
fn a_millisecond_over_the_budget_stays_in_one_frame() {
    // Three prints a millisecond; a budget below one print would split every run if allowed.
    let frames = decoded(&backfill_frames_within("WING27", tape(9), 1));
    let sizes: Vec<_> = frames.iter().map(|(_, t, _)| t.len()).collect();
    assert_eq!(sizes, [3, 3, 3], "one frame per millisecond");
}

#[test]
fn a_snapshot_out_of_time_order_goes_out_sorted_keeping_each_milliseconds_order() {
    let mut day = tape(6);
    day.swap(0, 5);
    let frames = decoded(&backfill_frames("WING27", day));
    let ids: Vec<_> = frames
        .into_iter()
        .flat_map(|(_, t, _)| t)
        .map(|t| t.trade_id.expect("id"))
        .collect();
    assert_eq!(ids, ["1", "2", "0", "5", "3", "4"]);
}
