//! The drain's routing, walked against a recording tab: real core, seams and
//! panes, every window effect written down in the order it was asked for.

use std::collections::VecDeque;
use std::time::Instant;

use quantick_drawings::DrawingId;
use quantick_engine::bar_registry::definitions::TICK;
use quantick_sources::feed_event::{FeedGap, MIN_MARKED_GAP_MS};
use quantick_sources::ohlcv::{OHLCV_BASE_INTERVAL_MS, OhlcvSlice};

use super::*;
use crate::pane_core::tests::ChartPane;
use crate::session_tests::{DAY, MINUTE, Shell, TAB, candle, trade};

/// One effect the drain asked of the window.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Call {
    Reset(DrainReset),
    EndLoading,
    /// The session act, by variant name.
    Act(String),
    /// A print on the live path: its time and the observation time.
    Live(i64, i64),
    SetSymbol,
    /// The paper mark moved to the print at this time.
    Seed(i64),
    Tick,
    ResetMarket,
    /// A pane's rebuild failed: both history waits came down.
    RebuildFailed,
    /// The rebuild wait was set to this.
    Rebuilding(bool),
    /// A depth event applied, observed at this time.
    Depth(u32, i64),
}

/// A tab whose window effects are recorded; live prints still fold into the
/// flow pane, as the window's live path does.
struct Owners {
    core: TabCore<DrawingId>,
    seams: TimelineSeams,
    integrity: FeedIntegrity,
    quote: VenueQuote,
    latest_trade_ms: Option<i64>,
    flow: ChartPane,
    context: Vec<ChartPane>,
    events: VecDeque<FeedEvent>,
    depth: VecDeque<Pull<u32>>,
    capturing: bool,
    closed_reported: bool,
    calls: Vec<Call>,
}

impl Owners {
    /// A tab with a flow pane and one context chart, holding `charted`.
    fn holding(charted: &[Trade]) -> Self {
        let mut flow = ChartPane::flow(1, TICK.of(1_000), String::new());
        let mut context = vec![ChartPane::time(2, MINUTE)];
        for pane in std::iter::once(&mut flow).chain(&mut context) {
            pane.ingest_backfill(charted);
        }
        Self {
            core: TabCore::new(
                "feed".to_owned(),
                "TEST".to_owned(),
                crate::tab_core::test_now(),
            ),
            seams: TimelineSeams::default(),
            integrity: FeedIntegrity::default(),
            quote: VenueQuote::default(),
            latest_trade_ms: None,
            flow,
            context,
            events: VecDeque::new(),
            depth: VecDeque::new(),
            capturing: true,
            closed_reported: false,
            calls: Vec::new(),
        }
    }

    /// Receive `events` at [`NOW`].
    fn receive(&mut self, events: impl IntoIterator<Item = FeedEvent>) -> bool {
        self.events.extend(events);
        receive_available(self, TAB, NOW)
    }

    /// A charted tab whose *load older* press is out, then reconnected
    /// onto a floor at [`FLOOR`].
    fn pressed_under_floor() -> Self {
        let mut owners = Self::holding(&charted());
        let mut shell = Shell::new(&[None]);
        let press = Act::PressHistory(quantick_sources::history_reach::HistoryReach::Sessions(1));
        shell.dispatch(&mut owners.core.session, press, Instant::now());
        owners.seams.arm(Some(FLOOR));
        owners
    }

    fn lives(&self) -> Vec<i64> {
        let lives = self.calls.iter().filter_map(|call| match call {
            Call::Live(ms, _) => Some(*ms),
            _ => None,
        });
        lives.collect()
    }

    fn acts(&self, name: &str) -> usize {
        let named = |call: &&Call| matches!(call, Call::Act(act) if act == name);
        self.calls.iter().filter(named).count()
    }
}

impl DrainOwners for Owners {
    type Pane = ChartPane;
    type Drawing = DrawingId;
    type Depth = u32;
    fn parts(&mut self) -> DrainParts<'_, ChartPane, DrawingId> {
        DrainParts {
            core: &mut self.core,
            seams: &mut self.seams,
            integrity: &mut self.integrity,
            quote: &mut self.quote,
            latest_trade_ms: &mut self.latest_trade_ms,
            stack: PaneStackMut {
                flow: &mut self.flow,
                context: &mut self.context,
            },
        }
    }
    fn next_event(&mut self) -> Option<FeedEvent> {
        self.events.pop_front()
    }
    fn hydration_reset(&mut self, reset: DrainReset) {
        self.calls.push(Call::Reset(reset));
    }
    fn end_history_loading(&mut self) {
        self.calls.push(Call::EndLoading);
    }
    fn act(&mut self, act: Act<'_>) {
        let named = format!("{act:?}");
        let name = named.split(['(', ' ', '{']).next().unwrap_or_default();
        self.calls.push(Call::Act(name.to_owned()));
    }
    fn live_trade(&mut self, trade: &Trade, received_at_ms: i64) {
        self.flow
            .ingest_live_trade_observed(trade, &mut |_, _, _, _| {});
        self.calls
            .push(Call::Live(trade.timestamp_ms, received_at_ms));
    }
    fn paper_set_symbol(&mut self) {
        self.calls.push(Call::SetSymbol);
    }
    fn paper_seed(&mut self, trade: &Trade) {
        self.calls.push(Call::Seed(trade.timestamp_ms));
    }
    fn observe_deal_counter(&mut self, _sample: DealSample) {}
    fn tick_deal_recording(&mut self) {
        self.calls.push(Call::Tick);
    }
    fn reset_market_state(&mut self) {
        self.calls.push(Call::ResetMarket);
    }
    fn history_rebuild_failed(&mut self) {
        self.calls.push(Call::RebuildFailed);
    }
    fn history_rebuilding(&mut self, rebuilding: bool) {
        self.calls.push(Call::Rebuilding(rebuilding));
    }
    fn next_depth(&mut self) -> Pull<u32> {
        self.depth.pop_front().unwrap_or(Pull::Empty)
    }
    fn apply_depth(&mut self, event: u32, received_at_ms: i64) {
        self.calls.push(Call::Depth(event, received_at_ms));
    }
    fn capturing_depth(&self) -> bool {
        self.capturing
    }
    fn depth_closed_reported(&mut self) -> &mut bool {
        &mut self.closed_reported
    }
}

/// The window's observation time.
const NOW: i64 = 9_000_000;
/// The market time the chart had reached when the feed reconnected.
const FLOOR: i64 = 600_000;

/// A print every second up to the floor, which the chart already holds.
fn charted() -> Vec<Trade> {
    (1..=FLOOR / 1_000).map(|s| trade(s * 1_000)).collect()
}

fn prints(times: &[i64]) -> Vec<Trade> {
    times.iter().map(|&ms| trade(ms)).collect()
}

/// A session that resumed onto the kept chart replays its window: only what
/// is past the floor is taken, as history — never the live path — the floor
/// goes with the first event, and the silence before the first fresh print
/// is marked. The same whichever event the venue carries the window on.
#[test]
fn a_resumed_window_keeps_only_what_is_past_the_floor_on_any_event() {
    let fresh = FLOOR + MIN_MARKED_GAP_MS + 1_000;
    let window = || prints(&[FLOOR - 1_000, FLOOR, fresh]);
    let rows: [(&str, FeedEvent, bool); 5] = [
        ("backfill", FeedEvent::Backfilled(window()), true),
        ("history page", FeedEvent::HistoryPrepended(window()), true),
        (
            "opening slice",
            FeedEvent::OpeningPrepended {
                trades: window(),
                remaining: None,
            },
            false,
        ),
        ("live", FeedEvent::Live(trade(fresh)), false),
        ("live batch", FeedEvent::LiveBatch(window()), false),
    ];
    for (row, event, ends_loading) in rows {
        let mut owners = Owners::holding(&charted());
        owners.seams.arm(Some(FLOOR));
        let live = owners.receive([event]);
        assert!(live, "{row}: the fresh print counts as ingested");
        assert!(
            !owners.seams.armed(),
            "{row}: the floor went with the event"
        );
        let gap = FeedGap {
            from_ms: FLOOR,
            to_ms: fresh,
        };
        assert_eq!(owners.seams.gaps(), [gap], "{row}: the silence is marked");
        assert_eq!(owners.lives(), [] as [i64; 0], "{row}: never the live path");
        assert_eq!(owners.core.history_trades, 1, "{row}: only the fresh print");
        assert_eq!(owners.latest_trade_ms, Some(fresh), "{row}");
        assert!(owners.calls.contains(&Call::Seed(fresh)), "{row}: the mark");
        let last = owners
            .flow
            .series
            .state
            .trades()
            .last()
            .map(|t| t.timestamp_ms);
        assert_eq!(last, Some(fresh), "{row}: the print reached the bars");
        let ended = owners.calls.contains(&Call::EndLoading);
        assert_eq!(ended, ends_loading, "{row}: the history wait");
    }
}

/// The floor lives for exactly one event, whatever it carried: an empty
/// window takes it, the *load older* page behind it is prepended rather than
/// swallowed (every older print is below the floor), and the print after
/// that is live again.
#[test]
fn the_floor_lives_for_one_event_even_an_empty_one() {
    let mut owners = Owners::holding(&charted());
    owners.seams.arm(Some(FLOOR));
    let live = owners.receive([
        FeedEvent::Backfilled(Vec::new()),
        FeedEvent::HistoryPrepended(prints(&[10, 20])),
        FeedEvent::Live(trade(FLOOR + 1_000)),
    ]);
    assert!(live);
    assert!(!owners.seams.armed());
    assert_eq!(owners.acts("HistoryPage"), 1, "the page is the run's");
    assert_eq!(owners.core.history_trades, 2);
    assert_eq!(owners.lives(), [FLOOR + 1_000]);
    assert!(
        owners.seams.gaps().is_empty(),
        "nothing fresh, nothing marked"
    );
}

/// A gap is marked only from the floor to the first print past it, and only
/// when that silence is long enough to be one.
#[test]
fn a_gap_is_marked_only_past_the_floor() {
    for (row, window, gap) in [
        ("all overlap", vec![FLOOR - 1_000, FLOOR], None),
        ("a short silence", vec![FLOOR, FLOOR + 1_000], None),
        (
            "a long silence",
            vec![FLOOR, FLOOR + MIN_MARKED_GAP_MS],
            Some(FLOOR + MIN_MARKED_GAP_MS),
        ),
    ] {
        let mut owners = Owners::holding(&charted());
        owners.seams.arm(Some(FLOOR));
        let live = owners.receive([FeedEvent::Backfilled(prints(&window))]);
        assert_eq!(live, window.last() > Some(&FLOOR), "{row}");
        let marked: Vec<_> = owners.seams.gaps().iter().map(|g| g.to_ms).collect();
        assert_eq!(marked, Vec::from_iter(gap), "{row}");
    }
}

/// History only seeds the mark — filling against the past would be
/// look-ahead — and every live print of a drain shares the drain's time.
#[test]
fn history_seeds_the_mark_and_live_prints_share_the_drains_time() {
    let mut owners = Owners::holding(&[]);
    let live = owners.receive([
        FeedEvent::Backfilled(prints(&[1_000, 2_000])),
        FeedEvent::Live(trade(3_000)),
        FeedEvent::LiveBatch(Vec::new()),
        FeedEvent::LiveBatch(prints(&[4_000, 5_000])),
    ]);
    assert!(live);
    assert_eq!(owners.core.history_trades, 2);
    assert!(owners.calls.contains(&Call::Seed(2_000)));
    let lives = owners.calls.iter().filter(|c| matches!(c, Call::Live(..)));
    let expected = [3_000, 4_000, 5_000].map(|ms| Call::Live(ms, NOW));
    assert_eq!(lives.cloned().collect::<Vec<_>>(), expected);
    assert_eq!(
        owners.context[0].series.state.trades().len(),
        2,
        "every pane"
    );
}

/// The run's own reply under a floor is the run's page, judged on what it
/// brought — not the recovery window — and the floor waits for that window.
#[test]
fn the_runs_reply_under_a_floor_is_paged_not_filtered() {
    let mut owners = Owners::pressed_under_floor();
    let live = owners.receive([FeedEvent::HistoryPrepended(prints(&[10, 20]))]);
    assert!(!live);
    assert!(
        owners.seams.armed(),
        "the reply leaves the floor for the window"
    );
    assert_eq!(owners.acts("HistoryPage"), 1);
    assert_eq!(owners.core.history_trades, 2);
    assert!(owners.calls.contains(&Call::EndLoading));
}

/// A refill owns its seam: the floor goes, the prints count as history and
/// never reach the live path, and the drain stops at its budget.
#[test]
fn a_refill_disarms_the_floor_and_waits_past_its_budget() {
    let mut owners = Owners::holding(&charted());
    owners.seams.arm(Some(FLOOR));
    let budget = i64::try_from(REFILL_PRINTS_PER_DRAIN).expect("fits");
    let hole: Vec<_> = (1..=budget).map(|n| trade(FLOOR + n)).collect();
    let live = owners.receive([
        FeedEvent::Refilled(hole),
        FeedEvent::Refilled(vec![trade(FLOOR + budget + 1)]),
    ]);
    assert!(live);
    assert!(!owners.seams.armed());
    assert!(owners.seams.gaps().is_empty(), "the feed owns the seam");
    assert_eq!(owners.core.history_trades, REFILL_PRINTS_PER_DRAIN);
    assert_eq!(owners.lives(), [] as [i64; 0]);
    assert!(owners.calls.contains(&Call::Seed(FLOOR + budget)));
    assert_eq!(owners.events.len(), 1, "the rest waits for the next frame");
    let state = &owners.flow.series.state;
    assert_eq!(
        state.backfill_trade_count(),
        charted().len(),
        "the hole is not labelled a second backfill"
    );
}

/// Each event that rebuilds readings tells the observer why.
#[test]
fn each_rebuild_tells_the_observer_why() {
    use DrainReset::{Hydration, ReplaySeek};
    let rows: [(&str, FeedEvent, &[Call]); 5] = [
        (
            "history page",
            FeedEvent::HistoryPrepended(Vec::new()),
            &[Call::Reset(Hydration), Call::EndLoading],
        ),
        (
            "backfill",
            FeedEvent::Backfilled(Vec::new()),
            &[Call::Reset(Hydration), Call::EndLoading],
        ),
        (
            "refill",
            FeedEvent::Refilled(Vec::new()),
            &[Call::Reset(Hydration)],
        ),
        (
            "opening slice",
            FeedEvent::OpeningPrepended {
                trades: Vec::new(),
                remaining: Some(2),
            },
            &[Call::Reset(Hydration), Call::Act("OpeningFill".to_owned())],
        ),
        (
            "rewind",
            FeedEvent::Reset,
            &[Call::Reset(ReplaySeek), Call::ResetMarket],
        ),
    ];
    for (row, event, calls) in rows {
        let mut owners = Owners::holding(&charted());
        owners.receive([event]);
        let head = &owners.calls[..calls.len().min(owners.calls.len())];
        assert_eq!(head, calls, "{row}");
    }
}

/// Venue candles drawn before the first print meet it at the seam: a
/// printless drain that lands prints refolds the prefix once, and a chart
/// that already had prints does not.
#[test]
fn a_printless_drain_refolds_once_when_venue_candles_are_held() {
    for (row, charted, refolds) in [("printless", Vec::new(), 1), ("printed", charted(), 0)] {
        let mut owners = Owners::holding(&charted);
        let mut shell = Shell::new(&[None, Some(5 * MINUTE)]);
        let session = &mut owners.core.session;
        shell.dispatch(session, Act::PollCandles { tab_id: TAB }, Instant::now());
        let bars = (0..60).map(|m| candle(19 * DAY + m * MINUTE)).collect();
        let reply = Act::CandleReply {
            tab_id: TAB,
            interval_ms: OHLCV_BASE_INTERVAL_MS,
            bars,
            slice: OhlcvSlice::Last { complete: true },
        };
        shell.dispatch(session, reply, Instant::now());
        assert!(owners.core.session.holds_venue_candles(), "{row}");
        let later = FLOOR + 1_000;
        owners.receive([
            FeedEvent::Live(trade(later)),
            FeedEvent::Live(trade(later + 1)),
        ]);
        assert_eq!(owners.acts("Refold"), refolds, "{row}");
    }
}

/// The book drain stops at its budget at the drain's time, and a closed
/// channel is reported once, only while the book is recorded.
#[test]
fn the_book_drain_stops_at_its_budget_and_reports_a_closed_channel_once() {
    let mut owners = Owners::holding(&[]);
    owners.depth = (1..=3).map(Pull::Item).collect();
    drain_book(&mut owners, 2, NOW);
    assert_eq!(owners.calls, [Call::Depth(1, NOW), Call::Depth(2, NOW)]);
    assert_eq!(owners.depth.len(), 1);
    for (row, capturing, reported) in [("recording", true, true), ("idle", false, false)] {
        let mut owners = Owners::holding(&[]);
        owners.capturing = capturing;
        owners.depth = VecDeque::from([Pull::Closed, Pull::Closed]);
        drain_book(&mut owners, 8, NOW);
        assert_eq!(
            owners.depth.len(),
            1,
            "{row}: a closed channel ends the drain"
        );
        assert_eq!(owners.closed_reported, reported, "{row}");
    }
}

/// The stages run in the order handed in, not a fixed one.
#[test]
fn the_source_drain_walks_its_stages_as_given() {
    let mut owners = Owners::holding(&[]);
    let stages = [
        SourceDrainStage::TickDealRecording,
        SourceDrainStage::ReceiveAvailable,
        SourceDrainStage::PrepareSymbol,
    ];
    drain_source(&mut owners, TAB, stages, NOW);
    assert_eq!(
        owners.calls,
        [Call::Tick, Call::Rebuilding(false), Call::SetSymbol]
    );
}

/// The new session's recovery window, landing while a page request is out,
/// spends the floor and is not taken for the run's reply; the reply behind it
/// is, and ends the history wait.
#[test]
fn the_recovery_window_is_not_taken_for_the_runs_reply() {
    let mut owners = Owners::pressed_under_floor();
    owners.receive([FeedEvent::HistoryPrepended(prints(&[FLOOR, FLOOR + 1_000]))]);
    assert!(!owners.seams.armed(), "the floor was spent");
    assert_eq!(owners.acts("HistoryPage"), 0, "not judged");
    assert!(
        !owners.calls.contains(&Call::EndLoading),
        "the reply is owed"
    );
    owners.receive([FeedEvent::HistoryPrepended(prints(&[10, 20]))]);
    assert_eq!(owners.acts("HistoryPage"), 1);
    assert!(owners.calls.contains(&Call::EndLoading));
}

/// One frame's publication walk, with nothing new on the feed.
fn publish(owners: &mut Owners) {
    drain_source(owners, TAB, [SourceDrainStage::ReceiveAvailable], NOW);
}

/// A failed rebuild brings both waits down and tells the session, and no
/// pane installs what the others prepared.
#[test]
fn a_failed_rebuild_clears_both_waits_and_tells_the_session_before_any_install() {
    let mut owners = Owners::holding(&charted());
    for pane in std::iter::once(&mut owners.flow).chain(&mut owners.context) {
        pane.receive_history(Arc::new(prints(&[10, 20])), true);
    }
    owners.context[0].fail_history_publication();
    publish(&mut owners);
    let rebuild_failed = Call::Act("RebuildFailed".to_owned());
    assert_eq!(owners.calls, [Call::RebuildFailed, rebuild_failed]);
    assert!(
        owners.flow.history_pending(),
        "the flow pane installed nothing"
    );
}

/// Once every pane's rebuild is ready, each installs it and the prefix
/// refolds once for all of them.
#[test]
fn a_ready_publication_installs_every_pane_and_refolds_once() {
    let mut owners = Owners::holding(&charted());
    for pane in std::iter::once(&mut owners.flow).chain(&mut owners.context) {
        pane.receive_history(Arc::new(prints(&[10, 20])), true);
    }
    let deadline = Instant::now() + std::time::Duration::from_secs(10);
    while owners.flow.history_pending() || owners.context[0].history_pending() {
        assert!(Instant::now() < deadline, "the recut never finished");
        owners.calls.clear();
        publish(&mut owners);
        std::thread::yield_now();
    }
    assert_eq!(
        owners.calls,
        [Call::Rebuilding(false), Call::Act("Refold".to_owned())]
    );
    for pane in std::iter::once(&owners.flow).chain(&owners.context) {
        assert_eq!(
            pane.series.state.trades().first().map(|t| t.timestamp_ms),
            Some(10)
        );
    }
}

/// Pages held for a run in flight wait for the run, not for a rebuild: the
/// rebuild wait stays down until the run ends.
#[test]
fn pages_held_for_a_running_run_are_not_a_rebuild() {
    let mut owners = Owners::pressed_under_floor();
    owners.seams.disarm();
    for pane in std::iter::once(&mut owners.flow).chain(&mut owners.context) {
        pane.hold_history(true);
        pane.receive_history(Arc::new(prints(&[10, 20])), true);
    }
    assert!(owners.core.session.history_reach_running());
    publish(&mut owners);
    assert_eq!(owners.calls, [Call::Rebuilding(false)]);
    owners.core.session = crate::TabSession::new();
    owners.calls.clear();
    publish(&mut owners);
    assert_eq!(
        owners.calls,
        [Call::Rebuilding(true)],
        "the same pages, no run"
    );
}

/// A confirmed loss lands on the integrity report and the remembered gaps,
/// never on the tape; a refill report is kept as the feed last sent it.
#[test]
fn continuity_and_refill_reports_reach_integrity_and_seams_but_not_the_tape() {
    use quantick_sources::config::{BackfillState, TapeBackfill};
    use quantick_sources::feed_event::FeedContinuity;
    let mut owners = Owners::holding(&charted());
    let held = owners.flow.series.state.trades().len();
    let gap = FeedGap {
        from_ms: 100,
        to_ms: 100,
    };
    let loss = FeedContinuity {
        gap: Some(gap),
        missing_messages: Some(3),
        non_monotonic: false,
    };
    let refill = TapeBackfill {
        from_ms: 100,
        to_ms: 900,
        state: BackfillState::Filling,
        received: 0,
    };
    owners.receive([FeedEvent::Continuity(loss), FeedEvent::RefillStatus(refill)]);
    assert_eq!(owners.seams.gaps(), [gap]);
    assert_eq!(owners.integrity.missing_messages, 3);
    assert_eq!(owners.integrity.last_refill, Some(refill));
    assert_eq!(owners.flow.series.state.trades().len(), held, "no print");
}

/// The decimals a market is written in count every price the drain hears,
/// history and candles included, and never go down; a configured tick or the
/// venue's own decimals still come first.
#[test]
fn a_markets_decimals_count_backfilled_prints_and_candles() {
    use quantick_engine::test_support::dec;
    use quantick_sources::config::ProviderKind;
    use quantick_stores::config::{FeedConfig, WidgetSetup};

    use crate::tab_quote::market_decimals;

    /// The name, the events, whether a floor is armed, the configured tick
    /// and the decimals expected.
    type Row = (
        &'static str,
        Vec<FeedEvent>,
        bool,
        Option<&'static str>,
        u32,
    );

    let tape = |prices: &[&str]| -> Vec<Trade> {
        let at = (1..).map(|second| FLOOR + second * 1_000);
        let print = |(ms, price): (i64, &&str)| Trade {
            price: dec(price),
            ..trade(ms)
        };
        at.zip(prices).map(print).collect()
    };
    let candles = |[low, high]: [&str; 2]| FeedEvent::OhlcvHistory {
        interval_ms: OHLCV_BASE_INTERVAL_MS,
        bars: vec![quantick_engine::Bar {
            low: dec(low),
            high: dec(high),
            ..candle(0)
        }],
        slice: OhlcvSlice::Last { complete: true },
    };
    let falling = || tape(&["5400.5", "5400.0"]);
    let backfill = || FeedEvent::Backfilled(falling());
    let opening = FeedEvent::OpeningPrepended {
        trades: falling(),
        remaining: None,
    };
    let later = [
        backfill(),
        candles(["5399", "5401"]),
        FeedEvent::Refilled(tape(&["5400"])),
    ];
    let venue_says = || FeedEvent::PriceDecimals(2);
    // Whether a resumed session is still behind the chart's floor.
    let armed = true;
    let rows: [Row; 10] = [
        ("candles", vec![candles(["34.8", "36.1"])], false, None, 1),
        ("small", vec![candles(["0.00001234", "1"])], false, None, 8),
        ("backfill", vec![backfill()], false, None, 1),
        (
            "page",
            vec![FeedEvent::HistoryPrepended(falling())],
            false,
            None,
            1,
        ),
        ("opening", vec![opening], false, None, 1),
        (
            "refill",
            vec![FeedEvent::Refilled(falling())],
            false,
            None,
            1,
        ),
        (
            "resumed",
            vec![FeedEvent::LiveBatch(falling())],
            armed,
            None,
            1,
        ),
        ("rounder later", later.into(), false, None, 1),
        ("venue", vec![venue_says(), backfill()], false, None, 2),
        ("tick", vec![venue_says(), backfill()], false, Some("5"), 0),
    ];
    for (row, events, armed, tick, decimals) in rows {
        let mut feed = FeedConfig::new("feed", "Feed", ProviderKind::Hyperliquid, &["TEST"]);
        let setup = WidgetSetup {
            tick: tick.map(str::to_owned),
            ..WidgetSetup::default()
        };
        feed.symbol_widgets.insert("TEST".to_owned(), setup);
        let mut owners = Owners::holding(&[]);
        if armed {
            owners.seams.arm(Some(FLOOR));
        }
        owners.receive(events);
        let written = market_decimals(Some(&feed), "TEST", &owners.quote);
        assert_eq!(written, decimals, "{row}");
    }
}

/// The gaps the seams remember reach the pane's chart, a marked one before
/// the print after it, so the bars it cuts say a gap touches them.
#[test]
fn the_panes_chart_holds_the_gaps_the_seams_mark() {
    use quantick_sources::feed_event::FeedContinuity;
    let mut owners = Owners::holding(&charted());
    let gap = FeedGap {
        from_ms: FLOOR,
        to_ms: FLOOR + 2_000,
    };
    let loss = FeedContinuity {
        gap: Some(gap),
        missing_messages: Some(1),
        non_monotonic: false,
    };
    owners.receive([FeedEvent::Continuity(loss)]);
    let held = |owners: &Owners| owners.flow.series.state.print_ranges().gaps().to_vec();
    assert_eq!(held(&owners), [(FLOOR, FLOOR + 2_000)]);

    let mut owners = Owners::holding(&charted());
    owners.seams.arm(Some(FLOOR));
    let fresh = FLOOR + MIN_MARKED_GAP_MS;
    owners.receive([FeedEvent::Backfilled(prints(&[fresh]))]);
    assert_eq!(held(&owners), [(FLOOR, fresh)]);
    let last = owners.flow.series.state.bars().len().checked_sub(1);
    let partial = owners.flow.series_read().partial_footprint_bar();
    let touched = (last.map(|index| owners.flow.series_read().footprint_bar(index)))
        .into_iter()
        .chain(partial)
        .any(|bar| bar.flow.gap == Some(true));
    assert!(touched, "the bar the fresh print lands in reads the gap");
}

/// A plugin replays a backfill before its gaps: the bars already cut read
/// the gap once it lands, on the minute chart that cut them.
#[test]
fn a_gap_that_lands_after_its_backfill_still_reaches_its_bars() {
    use quantick_sources::feed_event::FeedContinuity;
    let mut owners = Owners::holding(&[]);
    let history = prints(&[1_000, 61_000, 121_000, 300_000, 361_000]);
    let loss = FeedContinuity {
        gap: Some(FeedGap {
            from_ms: 121_000,
            to_ms: 300_000,
        }),
        missing_messages: None,
        non_monotonic: false,
    };
    owners.receive([FeedEvent::Backfilled(history), FeedEvent::Continuity(loss)]);
    let bars = owners.context[0].series_read().closed_footprint_bars();
    let gaps: Vec<_> = (bars.iter()).map(|bar| bar.flow.gap).collect();
    assert_eq!(gaps, [Some(false), Some(false), Some(true), Some(false)]);
}
