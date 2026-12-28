//! The bus's carrying out, walked against a recording tab: real core, seams
//! and panes, every channel send and loading wait written down in order.

use std::cell::RefCell;
use std::collections::VecDeque;

use quantick_drawings::DrawingId;
use quantick_engine::Trade;
use quantick_engine::bar_registry::definitions::TICK;
use quantick_sources::history_reach::HistoryReach;
use quantick_sources::ohlcv::{OHLCV_BASE_INTERVAL_MS, OhlcvSlice};

use super::*;
use crate::pane_core::tests::ChartPane;
use crate::session_tests::{DAY, HOUR, MINUTE, TAB, candle, trade};
use crate::{OlderCandles, Press};

/// One thing the bus asked of the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Call {
    /// A dispatch began: the history wait was read for it.
    Dispatch,
    /// A candle request (`true`) or an older-trades request put on the channel.
    Deliver(bool),
    Wait(Wait, WaitChange),
}

/// A tab whose channel and loading waits are recorded.
struct Owners {
    core: TabCore<DrawingId>,
    seams: TimelineSeams,
    flow: ChartPane,
    context: Vec<ChartPane>,
    /// What the channel does with every request.
    delivery: Delivery,
    /// Scripted answers to the history-wait read, one a dispatch; `false`
    /// once they run out.
    history_waits: RefCell<VecDeque<bool>>,
    calls: RefCell<Vec<Call>>,
}

impl Owners {
    /// A tab with a tick flow pane and one context chart of `interval_ms`,
    /// both holding a print a minute through one session.
    fn charted(interval_ms: i64) -> Self {
        let prints: Vec<Trade> = (0..=9 * 60)
            .map(|minute| trade(20 * DAY + 9 * HOUR + minute * MINUTE))
            .collect();
        let mut flow = ChartPane::flow(1, TICK.of(1_000), String::new());
        let mut context = vec![ChartPane::time(2, interval_ms)];
        for pane in std::iter::once(&mut flow).chain(&mut context) {
            pane.ingest_backfill(&prints);
        }
        Self {
            core: TabCore::new(
                "feed".to_owned(),
                "TEST".to_owned(),
                crate::tab_core::test_now(),
            ),
            seams: TimelineSeams::default(),
            flow,
            context,
            delivery: Delivery::Sent,
            history_waits: RefCell::default(),
            calls: RefCell::default(),
        }
    }

    /// Carry out `act` judged on a feed that pages trades and serves candles.
    fn run(&mut self, act: Act<'_>) -> SessionRun {
        carry_out(self, judged(capabilities()), act)
    }

    /// What the window was asked, without the dispatch marks.
    fn effects(&self) -> Vec<Call> {
        let calls = self.calls.borrow();
        let effects = calls.iter().filter(|call| **call != Call::Dispatch);
        effects.copied().collect()
    }
}

impl BusOwners for Owners {
    type Pane = ChartPane;
    type Drawing = DrawingId;
    fn parts(&mut self) -> BusParts<'_, ChartPane, DrawingId> {
        BusParts {
            core: &mut self.core,
            stack: PaneStackMut {
                flow: &mut self.flow,
                context: &mut self.context,
            },
            seams: &self.seams,
            first_visible: |_| None,
        }
    }
    fn feed_pages(&self) -> bool {
        true
    }
    fn history_wait(&self) -> bool {
        self.calls.borrow_mut().push(Call::Dispatch);
        self.history_waits.borrow_mut().pop_front().unwrap_or(false)
    }
    fn deliver(&mut self, request: FeedRequest) -> Delivery {
        let candles = matches!(request, FeedRequest::Candles { .. });
        self.calls.get_mut().push(Call::Deliver(candles));
        self.delivery
    }
    fn wait(&mut self, wait: Wait, change: WaitChange) {
        self.calls.get_mut().push(Call::Wait(wait, change));
    }
}

fn capabilities() -> FeedCapabilities {
    let mut capabilities = FeedCapabilities::none();
    capabilities.history_paging = true;
    capabilities.ohlcv_history = true;
    capabilities
}

fn judged(capabilities: FeedCapabilities) -> Judged {
    Judged::new(None, "feed", capabilities, Instant::now())
}

const YESTERDAY: HistoryReach = HistoryReach::Sessions(1);

/// The venue's answer to the opening candle request: an hour of minutes
/// the day before the tape.
fn opening_reply() -> Act<'static> {
    Act::CandleReply {
        tab_id: TAB,
        interval_ms: OHLCV_BASE_INTERVAL_MS,
        bars: (0..60).map(|m| candle(19 * DAY + m * MINUTE)).collect(),
        slice: OhlcvSlice::Last { complete: true },
    }
}

/// The press's page request is acknowledged in a dispatch of its own the
/// moment the channel answers, and the wait that ack raises is carried out
/// before the run returns.
#[test]
fn a_feed_ack_is_dispatched_before_the_effects_behind_it() {
    use Call::{Deliver, Dispatch};
    let mut owners = Owners::charted(5 * MINUTE);
    owners.run(Act::PressHistory(YESTERDAY));
    let begin = Call::Wait(Wait::OlderTrades, WaitChange::Begin);
    assert_eq!(
        *owners.calls.borrow(),
        [Dispatch, Dispatch, Deliver(false), Dispatch, begin],
        "press, resume, the request, its ack and the ack's wait"
    );
}

/// A press retries every failed rebuild first, and is judged against the tab
/// that retry left: idle, so it starts rather than queues.
#[test]
fn a_resume_is_judged_against_the_tab_its_earlier_effects_left() {
    let mut owners = Owners::charted(5 * MINUTE);
    owners.context[0].fail_history_publication();
    let run = owners.run(Act::PressHistory(YESTERDAY));
    assert!(!owners.context[0].history_failed(), "the retry ran first");
    assert_eq!(owners.core.session.last_press(), Some(Press::Start));
    assert!(run.sent);
}

/// The opening candles fold onto the time pane alone: its bit is set and the
/// tick pane's is not.
#[test]
fn an_installed_prefix_marks_only_its_own_pane_bit() {
    let mut owners = Owners::charted(5 * MINUTE);
    owners.run(Act::PollCandles { tab_id: TAB });
    let run = owners.run(opening_reply());
    assert_eq!(run.rebuilt_panes, 0b10);
    assert!(!run.sent);
}

/// A refused act is reported as the refusal and touches neither the channel
/// nor the waits.
#[test]
fn a_refusal_is_reported_and_carries_out_nothing() {
    let mut owners = Owners::charted(5 * MINUTE);
    let run = owners.run(Act::LoadOlderCandles { tab_id: TAB });
    let refused = Refusal::OlderCandles(OlderCandles::NotArrivedYet);
    assert_eq!(
        run,
        SessionRun {
            rebuilt_panes: 0,
            sent: false,
            refused: Some(refused),
        }
    );
    assert_eq!(*owners.calls.borrow(), [Call::Dispatch]);
}

/// `sent` says the channel queued the request; a busy or gone channel was
/// still asked, once.
#[test]
fn sent_is_true_only_when_the_channel_queued() {
    for (delivery, sent) in [
        (Delivery::Sent, true),
        (Delivery::Busy, false),
        (Delivery::Gone, false),
    ] {
        let mut owners = Owners::charted(5 * MINUTE);
        owners.delivery = delivery;
        let run = owners.run(Act::PressHistory(YESTERDAY));
        assert_eq!(run.sent, sent, "{delivery:?}");
        let asked = owners
            .effects()
            .into_iter()
            .filter(|c| matches!(c, Call::Deliver(_)));
        assert_eq!(asked.count(), 1, "{delivery:?}");
    }
}

/// A candle request's wait goes up when the channel takes it and comes down
/// when the answer installs, in that order.
#[test]
fn waits_reach_the_host_in_effect_order() {
    let mut owners = Owners::charted(5 * MINUTE);
    owners.run(Act::PollCandles { tab_id: TAB });
    owners.run(opening_reply());
    let venue = |change| Call::Wait(Wait::VenueCandles, change);
    assert_eq!(
        owners.effects(),
        [
            Call::Deliver(true),
            venue(WaitChange::Begin),
            venue(WaitChange::End)
        ]
    );
}

/// The press is dispatched idle, but a page comes to be owed before its
/// resume is judged: the resume reads the wait again and queues.
#[test]
fn the_history_wait_is_read_again_on_every_dispatch() {
    let mut owners = Owners::charted(5 * MINUTE);
    owners.history_waits = RefCell::new(VecDeque::from([false, true]));
    owners.run(Act::PressHistory(YESTERDAY));
    assert_eq!(owners.core.session.last_press(), Some(Press::Queued));
    assert_eq!(
        *owners.calls.borrow(),
        [Call::Dispatch, Call::Dispatch],
        "press, then resume, and nothing sent"
    );
}

/// Without a config the feed names no provider and a run reaches as far as
/// the default bounds; with one, both are the config's.
#[test]
fn without_a_config_the_run_is_judged_on_the_feeds_own_capabilities() {
    let config = crate::tab_core_tests::config();
    let now = Instant::now();
    let rows = [
        ("no config", None, None, ReachBounds::default()),
        (
            "config",
            Some(&config),
            Some(ProviderKind::Binance),
            config.history.reach_bounds(),
        ),
    ];
    for (row, config, provider, reach_bounds) in rows {
        let judged = Judged::new(config, "alpha", capabilities(), now);
        assert_eq!(judged.capabilities, capabilities(), "{row}");
        assert_eq!(judged.provider, provider, "{row}");
        assert_eq!(judged.reach_bounds, reach_bounds, "{row}");
    }
    let mut owners = Owners::charted(5 * MINUTE);
    let mut capabilities = capabilities();
    capabilities.ohlcv_history = false;
    carry_out(
        &mut owners,
        judged(capabilities),
        Act::PollCandles { tab_id: TAB },
    );
    assert!(owners.effects().is_empty(), "the feed serves no candles");
}
