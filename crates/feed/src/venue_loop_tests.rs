use super::*;
use quantick_sources::ohlcv::OhlcvSlice;

fn fetch(before_ms: Option<i64>) -> FeedCommand {
    FeedCommand::FetchOhlcv {
        interval_ms: quantick_sources::ohlcv::OHLCV_DAILY_INTERVAL_MS,
        span_ms: 60_000,
        slice_ms: Some(10_000),
        before_ms,
    }
}

#[test]
fn every_interval_the_session_asks_for_is_served_by_both_venues() {
    use quantick_sources::candle_series::NATIVE_CANDLE_INTERVALS_MS;
    for interval_ms in NATIVE_CANDLE_INTERVALS_MS {
        assert!(
            quantick_feed_binance::kline_interval_for(interval_ms).is_some(),
            "Binance serves no kline at {interval_ms} ms"
        );
        assert!(
            quantick_feed_hyperliquid::candle_interval_for(interval_ms).is_some(),
            "Hyperliquid serves no candle at {interval_ms} ms"
        );
    }
}
#[test]
fn a_slot_is_busy_only_while_its_task_runs() {
    assert_eq!(Slot::observe(None), Slot::Free);
    assert_eq!(Slot::observe(Some(true)), Slot::Free);
    assert_eq!(Slot::observe(Some(false)), Slot::Busy);
}

#[test]
fn a_closed_command_channel_shuts_the_loop_down() {
    assert_eq!(
        plan_command(None, Slot::Busy, Slot::Busy),
        CommandPlan::Shutdown
    );
}

#[test]
fn a_free_fetch_slot_starts_the_fetch_and_a_busy_one_refuses() {
    assert_eq!(
        plan_command(Some(fetch(Some(5))), Slot::Free, Slot::Free),
        CommandPlan::StartOhlcv {
            interval_ms: quantick_sources::ohlcv::OHLCV_DAILY_INTERVAL_MS,
            span_ms: 60_000,
            slice_ms: Some(10_000),
            before_ms: Some(5),
        }
    );
    assert_eq!(
        plan_command(Some(fetch(None)), Slot::Free, Slot::Busy),
        CommandPlan::RefuseOhlcv {
            interval_ms: quantick_sources::ohlcv::OHLCV_DAILY_INTERVAL_MS,
            span_ms: 60_000,
            before_ms: None,
        }
    );
}

#[test]
fn enabling_a_running_capture_keeps_it_and_a_stopped_one_is_replaced() {
    let enable = || FeedCommand::SetBookCapture {
        enabled: true,
        initial_generation: 7,
    };
    assert_eq!(
        plan_command(Some(enable()), Slot::Busy, Slot::Free),
        CommandPlan::KeepBook {
            initial_generation: 7
        }
    );
    assert_eq!(
        plan_command(Some(enable()), Slot::Free, Slot::Free),
        CommandPlan::ReplaceBook {
            initial_generation: 7,
            stop_reason: "finished_before_enable",
        }
    );
}

#[test]
fn disabling_stops_and_restarting_always_replaces() {
    let disable = FeedCommand::SetBookCapture {
        enabled: false,
        initial_generation: 3,
    };
    assert_eq!(
        plan_command(Some(disable), Slot::Busy, Slot::Free),
        CommandPlan::StopBook { reason: "disabled" }
    );
    for book in [Slot::Free, Slot::Busy] {
        assert_eq!(
            plan_command(
                Some(FeedCommand::RestartBookCapture {
                    initial_generation: 9
                }),
                book,
                Slot::Free,
            ),
            CommandPlan::ReplaceBook {
                initial_generation: 9,
                stop_reason: "restart",
            }
        );
    }
}

#[test]
fn history_paging_passes_through_and_replay_transport_is_ignored() {
    assert_eq!(
        plan_command(
            Some(FeedCommand::LoadOlder { count: 500 }),
            Slot::Busy,
            Slot::Busy
        ),
        CommandPlan::LoadOlder { count: 500 }
    );
    assert_eq!(
        plan_command(
            Some(FeedCommand::Replay(
                quantick_replay::clock::ReplayControl::Pause
            )),
            Slot::Free,
            Slot::Free
        ),
        CommandPlan::Ignore
    );
}

#[test]
fn only_the_closing_candle_reply_frees_the_fetch_slot() {
    assert!(!ohlcv_reply_frees_slot(OhlcvSlice::More));
    assert!(ohlcv_reply_frees_slot(OhlcvSlice::Refused));
    assert!(ohlcv_reply_frees_slot(OhlcvSlice::Last { complete: false }));
}
