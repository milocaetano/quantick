use super::*;
use crate::config::ProviderKind;

/// A healthy connected feed whose tape is current: the baseline every test
/// below perturbs one field of.
fn healthy(notice: &FeedNotice) -> StallInput<'_> {
    StallInput {
        notice,
        connection_since_ms: 0,
        connection: FeedConnectionState::Connected,
        tape_age_ms: Some(50),
        attached_ms: 0,
        recovery_hint: &ProviderKind::MetaTrader.manifest().recovery_hint,
        provider_name: "MetaTrader 5 — B3",
        replaying: false,
    }
}

#[test]
fn a_working_feed_says_nothing() {
    let notice = FeedNotice::Clear;
    assert_eq!(assess(&healthy(&notice), 10_000), None);
}

#[test]
fn a_first_connection_escalates_only_after_its_budget() {
    let notice = FeedNotice::working("connecting to MetaTrader 5");
    let input = StallInput {
        connection: FeedConnectionState::Connecting,
        tape_age_ms: None,
        ..healthy(&notice)
    };
    assert_eq!(
        assess(&input, FIRST_CONNECT_BUDGET_MS - 1),
        None,
        "inside the budget this is still progress"
    );
    let stall = assess(&input, FIRST_CONNECT_BUDGET_MS).expect("the budget ran out");
    assert_eq!(stall.primary, Recovery::Reconnect);
    assert!(
        stall.headline.contains("has not connected"),
        "the headline states what was observed: {}",
        stall.headline
    );
    assert!(
        !stall.next_step.is_empty(),
        "an escalation without a next step is the mute card again"
    );
}

#[test]
fn a_reconnect_loop_escalates_on_its_own_shorter_budget() {
    let notice = FeedNotice::reconnecting("MetaTrader 5 disconnected — reconnecting");
    let input = StallInput {
        connection: FeedConnectionState::Reconnecting,
        connection_since_ms: 1_000,
        ..healthy(&notice)
    };
    assert_eq!(assess(&input, 1_000 + RECONNECT_BUDGET_MS - 1), None);
    let stall = assess(&input, 1_000 + RECONNECT_BUDGET_MS).expect("the budget ran out");
    assert_eq!(stall.primary, Recovery::Reconnect);
    assert!(stall.headline.contains("dropped"), "{}", stall.headline);
}

/// The frozen terminal: the socket is open, the transport reports
/// connected, and nothing comes down it. Before this it was reported as
/// nothing at all.
#[test]
fn a_connected_transport_that_went_silent_is_a_stall() {
    let notice = FeedNotice::Clear;
    let input = StallInput {
        tape_age_ms: Some(SILENT_BUDGET_MS),
        ..healthy(&notice)
    };
    let stall = assess(&input, 0).expect("silence past the budget is a stall");
    assert_eq!(
        stall.primary,
        Recovery::Reconnect,
        "a Reload would erase the recorded L2"
    );
    assert!(
        stall.headline.contains("has sent nothing"),
        "{}",
        stall.headline
    );
    assert!(
        !stall.headline.contains("connecting"),
        "a bridge that connected and went quiet is not connecting: {}",
        stall.headline
    );
}

/// Silence is also what a closed market looks like, so the next step is
/// phrased as a check rather than an accusation.
#[test]
fn the_silent_next_step_survives_a_closed_market() {
    let notice = FeedNotice::Clear;
    let input = StallInput {
        tape_age_ms: Some(SILENT_BUDGET_MS * 30),
        ..healthy(&notice)
    };
    let stall = assess(&input, 0).expect("still a stall");
    assert!(
        stall.next_step.starts_with("If the market is open,"),
        "{}",
        stall.next_step
    );
}

/// The two stalls are not the same news. A broken transport is broken
/// however you read it; a quiet tape is also a closed exchange, and an
/// alarm every night is an alarm nobody sees.
#[test]
fn silence_offers_the_controls_without_the_alarm() {
    let notice = FeedNotice::Clear;
    let silent = StallInput {
        tape_age_ms: Some(SILENT_BUDGET_MS),
        ..healthy(&notice)
    };
    assert!(!assess(&silent, 0).expect("a stall").needs_attention);

    let connecting = StallInput {
        connection: FeedConnectionState::Connecting,
        tape_age_ms: None,
        ..healthy(&notice)
    };
    assert!(
        assess(&connecting, FIRST_CONNECT_BUDGET_MS)
            .expect("a stall")
            .needs_attention
    );
}

#[test]
fn a_provider_that_named_its_own_reason_is_never_overridden() {
    let notice = FeedNotice::attention(
        "MetaTrader is not running",
        "Open MetaTrader 5 and attach QuantickBridge.",
    );
    let input = StallInput {
        connection: FeedConnectionState::Connecting,
        tape_age_ms: None,
        ..healthy(&notice)
    };
    assert_eq!(
        assess(&input, FIRST_CONNECT_BUDGET_MS * 10),
        None,
        "the feed's own diagnosis is better than an inferred one"
    );
}

#[test]
fn a_replay_is_never_diagnosed() {
    let notice = FeedNotice::Clear;
    let input = StallInput {
        replaying: true,
        tape_age_ms: Some(SILENT_BUDGET_MS * 10),
        ..healthy(&notice)
    };
    assert_eq!(
        assess(&input, 0),
        None,
        "the gap between two recorded prints is data, not trouble"
    );
}

/// Nothing has ever arrived on a connected transport. A fresh one is not
/// stalled — but one that has been open past the budget with nothing down
/// it is, and it used to be the one shape that reported nothing at all.
///
/// This reverses a deliberate call. When the budget was written, silence
/// from birth was survivable without a report: the notice card drew on any
/// empty pane and the status bar carried a recovery pair on a full one.
/// The corner replaced both, so a branch that reports nothing is now a
/// chart with no way out — a trader watching a spinner over an empty chart
/// whose only exit is closing the application, which is the exact failure
/// the card was built to end.
///
/// No age is invented. "How long has this socket been open with nothing
/// down it" is measured from the transport's own state change, and the
/// budget is what keeps a fresh feed quiet.
#[test]
fn a_connected_feed_with_nothing_on_it_stalls_once_the_budget_runs_out() {
    let notice = FeedNotice::Clear;
    let fresh = StallInput {
        tape_age_ms: None,
        ..healthy(&notice)
    };
    assert_eq!(
        assess(&fresh, SILENT_BUDGET_MS - 1),
        None,
        "a feed that just landed is not stalled, it is new"
    );

    let stall = assess(&fresh, SILENT_BUDGET_MS).expect("an open socket with nothing on it");
    assert!(
        stall.headline.contains("sent nothing"),
        "the words are the ones a tape that went quiet gets: {}",
        stall.headline
    );
    assert_eq!(
        stall.primary,
        Recovery::Reconnect,
        "a Reload would erase the recorded L2"
    );
    // And a tape that *has* printed is still judged on its own age rather
    // than on how long the socket has been up.
    let printed = StallInput {
        tape_age_ms: Some(0),
        ..healthy(&notice)
    };
    assert_eq!(assess(&printed, 10_000_000), None);
}

#[test]
fn durations_read_as_a_status_line_writes_them() {
    assert_eq!(spoken_ms(0), "0 s");
    assert_eq!(spoken_ms(45_000), "45 s");
    assert_eq!(spoken_ms(MINUTES_ABOVE_S * 1_000 - 1), "89 s");
    assert_eq!(spoken_ms(MINUTES_ABOVE_S * 1_000), "1 min");
    assert_eq!(spoken_ms(600_000), "10 min");
    assert_eq!(spoken_ms(HOURS_ABOVE_MIN * 60_000 - 1), "89 min");
    assert_eq!(spoken_ms(HOURS_ABOVE_MIN * 60_000), "2 h");
    assert_eq!(
        spoken_ms(119 * 60_000),
        "2 h",
        "an hour truncated loses the same order as the reading"
    );
    // The case this tier exists for: a chart opened before the open, on
    // the session that closed the afternoon before.
    assert_eq!(spoken_ms(14 * 3_600_000), "14 h");
    assert_eq!(
        spoken_ms(-5),
        "0 s",
        "a clock that stepped back is not news"
    );
}

/// The hook has to photograph the real thing, so every shape it can ask
/// for must produce exactly what the corresponding branch of `assess`
/// produces.
#[test]
fn the_hook_shows_the_words_a_real_stall_writes() {
    let notice = FeedNotice::Clear;
    let name = "MetaTrader 5 — B3";

    let connecting = StallInput {
        connection: FeedConnectionState::Connecting,
        tape_age_ms: None,
        ..healthy(&notice)
    };
    assert_eq!(
        assess(&connecting, FIRST_CONNECT_BUDGET_MS),
        Some(
            ForcedStall::FirstConnect
                .stall(&ProviderKind::MetaTrader.manifest().recovery_hint, name)
        )
    );

    let reconnecting = StallInput {
        connection: FeedConnectionState::Reconnecting,
        ..healthy(&notice)
    };
    assert_eq!(
        assess(&reconnecting, RECONNECT_BUDGET_MS),
        Some(
            ForcedStall::Reconnect.stall(&ProviderKind::MetaTrader.manifest().recovery_hint, name)
        )
    );

    let silent = StallInput {
        tape_age_ms: Some(SILENT_BUDGET_MS),
        ..healthy(&notice)
    };
    assert_eq!(
        assess(&silent, 0),
        Some(ForcedStall::Silent.stall(&ProviderKind::MetaTrader.manifest().recovery_hint, name))
    );
}

#[test]
fn recovery_names_itself_and_its_opposite() {
    assert_eq!(Recovery::Reconnect.label(), "Reconnect");
    assert_eq!(Recovery::Reload.label(), "Reload");
    assert_eq!(Recovery::Reconnect.wire_name(), "reconnect");
    assert_eq!(Recovery::Reload.wire_name(), "reload");
    assert_eq!(Recovery::Reconnect.other(), Recovery::Reload);
    assert_eq!(Recovery::Reload.other(), Recovery::Reconnect);
}
