//! The command bus, driven the way the window drives it: one act, the facts
//! it is judged against, and the effects carried out by a stub shell.

use super::*;
use quantick_engine::{Side, Trade};
use quantick_sources::candles::OlderCandles;
use quantick_sources::history_reach::{Outage, ReachBounds};
use rust_decimal::Decimal;

pub(crate) const MINUTE: i64 = 60 * 1_000;
pub(crate) const HOUR: i64 = 60 * MINUTE;
pub(crate) const DAY: i64 = 24 * HOUR;
pub(crate) const TAB: u64 = 7;

pub(crate) fn trade(ms: i64) -> Trade {
    Trade {
        agg_id: ms as u64,
        timestamp_ms: ms,
        price: Decimal::ONE,
        quantity: Decimal::ONE,
        side: Side::Buy,
    }
}

pub(crate) fn candle(open_time: i64) -> Bar {
    Bar {
        open_time,
        close_time: open_time + MINUTE - 1,
        open: Decimal::ONE,
        high: Decimal::ONE,
        low: Decimal::ONE,
        close: Decimal::ONE,
        buy_volume: Decimal::ONE,
        sell_volume: Decimal::ZERO,
        trade_count: 1,
    }
}

/// A print a minute from 09:00 to 18:00 of `day`.
fn session(day: i64) -> Vec<Trade> {
    (0..=9 * 60)
        .map(|minute| trade(day * DAY + 9 * HOUR + minute * MINUTE))
        .collect()
}

/// The window's half of the bus: the tab facts it hands in, and what it
/// does with each effect — a feed that takes every request, panes that hold
/// what they were told.
pub(crate) struct Shell {
    tape: quantick_engine::trade_tape::TradeTape,
    intervals: Vec<Option<i64>>,
    capabilities: FeedCapabilities,
    sent: Vec<FeedRequest>,
    delivery: Delivery,
    prefixes: Vec<usize>,
    held: bool,
    waits: Vec<(Wait, WaitChange)>,
    refusals: Vec<Refusal>,
}

impl Shell {
    pub(crate) fn new(intervals: &[Option<i64>]) -> Self {
        let mut capabilities = FeedCapabilities::none();
        capabilities.history_paging = true;
        capabilities.ohlcv_history = true;
        Self {
            tape: session(20).into_iter().collect(),
            intervals: intervals.to_vec(),
            capabilities,
            sent: Vec::new(),
            delivery: Delivery::Sent,
            prefixes: vec![0; intervals.len()],
            held: false,
            waits: Vec::new(),
            refusals: Vec::new(),
        }
    }

    pub(crate) fn dispatch(&mut self, session: &mut TabSession, act: Act<'_>, now: Instant) {
        let first_bar = candle(20 * DAY + 9 * HOUR);
        let panes: Vec<PaneView<'_>> = self
            .intervals
            .iter()
            .map(|&interval_ms| PaneView {
                interval_ms,
                first_print_open_ms: None,
                first_bar: Some(&first_bar),
                partial: None,
                rebuild_pending: false,
                rebuild_failed: false,
                first_visible_slot: None,
            })
            .collect();
        let view = TabView {
            symbol: "TEST",
            capabilities: self.capabilities,
            feed_pages: self.capabilities.history_paging,
            panes: &panes,
            tape: &self.tape,
            history_wait: false,
            outages: &Vec::<Outage>::new,
            provider: None,
            page_step: 2_000,
            reach_bounds: ReachBounds::default(),
        };
        let effects = match session.dispatch(Msg { act, tab: &view }, now) {
            Ok(effects) => effects,
            Err(refusal) => {
                self.refusals.push(refusal);
                return;
            }
        };
        drop(panes);
        for effect in effects {
            match effect {
                Effect::Feed(request) => {
                    if self.delivery == Delivery::Sent {
                        self.sent.push(request);
                    }
                    let delivery = self.delivery;
                    self.dispatch(session, Act::FeedAck { request, delivery }, now);
                }
                Effect::InstallPrefix { pane, bars, .. } => self.prefixes[pane] = bars.len(),
                Effect::HoldPages(held) => self.held = held,
                Effect::RetryRebuilds => {}
                Effect::Wait(wait, change) => self.waits.push((wait, change)),
                Effect::Resume(resume) => self.dispatch(session, Act::Resume(resume), now),
            }
        }
    }
}

const YESTERDAY: HistoryReach = HistoryReach::Sessions(1);

#[test]
fn a_press_on_an_idle_chart_asks_for_one_page_and_holds_the_panes() {
    let mut session = TabSession::new();
    let mut shell = Shell::new(&[None]);
    let now = Instant::now();
    shell.dispatch(&mut session, Act::PressHistory(YESTERDAY), now);
    assert!(matches!(
        shell.sent.as_slice(),
        [FeedRequest::OlderTrades { .. }]
    ));
    assert!(shell.held, "a run holds every pane's rebuild");
    assert_eq!(shell.waits, [(Wait::OlderTrades, WaitChange::Begin)]);
    let snapshot = session.snapshot();
    assert_eq!(snapshot.last_press, Some(Press::Start));
    assert!(matches!(snapshot.run, RunStatus::Loading(_)));
    assert_eq!(
        snapshot.main_reach, YESTERDAY,
        "the press sets the main click"
    );
}

#[test]
fn a_press_behind_the_opening_fill_queues_and_begins_when_it_lands() {
    let mut session = TabSession::new();
    let mut shell = Shell::new(&[None]);
    let now = Instant::now();
    shell.dispatch(&mut session, Act::OpeningFill(Some(3)), now);
    shell.dispatch(&mut session, Act::PressHistory(YESTERDAY), now);
    assert!(shell.sent.is_empty());
    assert_eq!(session.snapshot().last_press, Some(Press::Queued));
    shell.dispatch(&mut session, Act::OpeningFill(Some(0)), now);
    assert_eq!(
        session.opening_slices_remaining(),
        None,
        "zero left is no fill"
    );
    let policy = HistoryPolicy {
        progressive: true,
        venue_lead_in: false,
        frame: HistoryFrame::default(),
    };
    shell.dispatch(&mut session, Act::MirrorPolicy(policy), now);
    assert_eq!(shell.sent.len(), 1, "the queued press began on the poll");
}

#[test]
fn a_second_press_while_one_runs_is_refused_and_changes_nothing() {
    let mut session = TabSession::new();
    let mut shell = Shell::new(&[None]);
    let now = Instant::now();
    shell.dispatch(&mut session, Act::PressHistory(YESTERDAY), now);
    shell.dispatch(
        &mut session,
        Act::PressHistory(HistoryReach::Sessions(5)),
        now,
    );
    assert_eq!(shell.refusals, [Refusal::AlreadyRunning]);
    assert_eq!(shell.sent.len(), 1);
    assert_eq!(session.main_history_reach(), YESTERDAY);
}

#[test]
fn a_press_not_yet_judged_carries_no_verdict_from_the_one_before() {
    let mut session = TabSession::new();
    let mut shell = Shell::new(&[None]);
    let now = Instant::now();
    shell.dispatch(&mut session, Act::PressHistory(YESTERDAY), now);
    assert_eq!(session.last_press(), Some(Press::Start));
    let view = TabView {
        symbol: "TEST",
        capabilities: shell.capabilities,
        feed_pages: true,
        panes: &[],
        tape: &shell.tape,
        history_wait: false,
        outages: &Vec::<Outage>::new,
        provider: None,
        page_step: 2_000,
        reach_bounds: ReachBounds::default(),
    };
    let act = HistoryAct::Press(HistoryReach::Sessions(5)).act();
    // Only the first half: the judgement follows as a resume not carried out.
    let effects = session.dispatch(Msg { act, tab: &view }, now);
    assert!(matches!(
        effects.as_deref(),
        Ok([Effect::RetryRebuilds, ..])
    ));
    assert_eq!(session.last_press(), None);
}

/// A press in flight has no outcome yet, so it leaves no sentence from
/// before hanging over it.
#[test]
fn a_press_clears_the_note_the_last_one_left() {
    let mut session = TabSession::new();
    let mut shell = Shell::new(&[None]);
    let now = Instant::now();
    shell.dispatch(&mut session, Act::RaiseNote("left over".to_owned()), now);
    assert_eq!(session.history_note(), Some("left over"));
    shell.dispatch(&mut session, Act::PressHistory(YESTERDAY), now);
    assert_eq!(session.history_note(), None);
}

#[test]
fn a_page_that_never_left_ends_the_run_and_releases_the_panes() {
    let mut session = TabSession::new();
    let mut shell = Shell::new(&[None]);
    shell.delivery = Delivery::Gone;
    shell.dispatch(&mut session, Act::PressHistory(YESTERDAY), Instant::now());
    assert!(!shell.held);
    assert_eq!(session.history_status(), RunStatus::Idle);
    assert!(session.history_note().is_some(), "never silent");
    assert!(
        shell.waits.is_empty(),
        "no wait for a request that is not out"
    );
}

#[test]
fn cancel_ends_the_run_with_a_note_that_lingers_for_the_time_it_is_told() {
    let mut session = TabSession::new();
    let mut shell = Shell::new(&[None]);
    let pressed = Instant::now();
    shell.dispatch(&mut session, Act::PressHistory(YESTERDAY), pressed);
    shell.dispatch(&mut session, Act::CancelHistory, pressed);
    assert!(matches!(
        session.snapshot().last_cancel,
        Some(Cancelled::Run(_))
    ));
    assert!(!shell.held);
    assert!(
        session
            .history_note()
            .is_some_and(|note| note.contains("cancelled")),
        "a cancel says where it stopped"
    );
    shell.dispatch(
        &mut session,
        Act::ExpireNote,
        pressed + HISTORY_NOTE_LINGER / 2,
    );
    assert!(session.history_note().is_some(), "still lingering");
    shell.dispatch(&mut session, Act::ExpireNote, pressed + HISTORY_NOTE_LINGER);
    assert!(
        session.history_note().is_none(),
        "gone once told it is time"
    );
    shell.dispatch(&mut session, Act::CancelHistory, pressed);
    assert_eq!(session.snapshot().last_cancel, Some(Cancelled::Nothing));
}

#[test]
fn a_time_pane_asks_for_candles_once_and_installs_what_arrives() {
    let mut session = TabSession::new();
    let mut shell = Shell::new(&[None, Some(5 * MINUTE)]);
    let now = Instant::now();
    shell.dispatch(&mut session, Act::PollCandles { tab_id: TAB }, now);
    shell.dispatch(&mut session, Act::PollCandles { tab_id: TAB }, now);
    let [FeedRequest::Candles { purpose, .. }] = shell.sent.as_slice() else {
        panic!("one candle request, got {:?}", shell.sent);
    };
    assert_eq!(*purpose, CandlePurpose::Opening);
    assert!(session.snapshot().candles_pending);
    let bars: Vec<Bar> = (0..60)
        .map(|minute| candle(19 * DAY + minute * MINUTE))
        .collect();
    shell.dispatch(
        &mut session,
        Act::CandleReply {
            tab_id: TAB,
            interval_ms: quantick_sources::ohlcv::OHLCV_BASE_INTERVAL_MS,
            bars,
            slice: OhlcvSlice::Last { complete: true },
        },
        now,
    );
    assert_eq!(session.venue_candles_held(), 60);
    assert_eq!(
        shell.prefixes,
        [0, 12],
        "folded to 5m on the time pane only"
    );
    assert_eq!(
        shell.waits,
        [
            (Wait::VenueCandles, WaitChange::Begin),
            (Wait::VenueCandles, WaitChange::End)
        ]
    );
}

/// The minutes fold to each time pane's interval; one sent after a minute of
/// a later bucket is counted per pane, labelled rather than reordered.
#[test]
fn a_minute_out_of_order_is_counted_on_each_folded_panes_status() {
    let mut session = TabSession::new();
    let mut shell = Shell::new(&[None, Some(5 * MINUTE)]);
    poll(&mut shell, &mut session);
    let mut bars = minutes_before(20 * DAY, 60);
    // Minute 4 of the first 5m bucket lands after minute 5 opened the next.
    bars.swap(4, 5);
    let complete = OhlcvSlice::Last { complete: true };
    answer(
        &mut shell,
        &mut session,
        quantick_sources::ohlcv::OHLCV_BASE_INTERVAL_MS,
        bars,
        complete,
    );
    let late = |interval_ms| {
        session
            .candle_status(interval_ms)
            .map(|status| status.late_candles)
    };
    assert_eq!(
        late(Some(5 * MINUTE)),
        Some(1),
        "5m: a bucket behind the forming one"
    );
    assert_eq!(
        late(Some(15 * MINUTE)),
        Some(1),
        "15m: closes before the forming bar's close"
    );
    assert_eq!(late(Some(HOUR)), Some(1), "1h: one bucket, the close kept");
    assert_eq!(late(None), None, "a pane reading no candles has no status");
}

/// A push feed replacing its block mid-run: the slices of the abandoned answer
/// still in flight are dropped rather than folded onto a base they no longer
/// belong to, what is drawn stays drawn, and only the abandoned run's closing
/// slice frees the tab to ask again — once.
#[test]
fn slices_of_a_superseded_answer_are_dropped_and_the_tab_asks_again() {
    let mut session = TabSession::new();
    let mut shell = Shell::new(&[None, Some(MINUTE)]);
    let now = Instant::now();
    let minutes = |from: i64, to: i64| -> Vec<Bar> {
        (from..to)
            .map(|minute| candle(19 * DAY + minute * MINUTE))
            .collect()
    };
    let reply = |bars, slice| Act::CandleReply {
        tab_id: TAB,
        interval_ms: quantick_sources::ohlcv::OHLCV_BASE_INTERVAL_MS,
        bars,
        slice,
    };
    shell.dispatch(&mut session, Act::PollCandles { tab_id: TAB }, now);
    shell.dispatch(&mut session, reply(minutes(40, 60), OhlcvSlice::More), now);
    assert_eq!(shell.prefixes, [0, 20]);

    // The feed stored a fresh block: the base being built is abandoned.
    session.forget_candle_generations();
    shell.dispatch(&mut session, Act::PollCandles { tab_id: TAB }, now);
    for slice in [OhlcvSlice::More, OhlcvSlice::Last { complete: true }] {
        shell.dispatch(&mut session, reply(minutes(0, 40), slice), now);
        shell.dispatch(&mut session, Act::PollCandles { tab_id: TAB }, now);
    }
    assert_eq!(shell.prefixes, [0, 20], "the leftovers extended nothing");
    assert_eq!(
        shell.sent.len(),
        2,
        "the abandoned run's closing slice freed the tab to ask again, once"
    );
    assert!(
        session.snapshot().candles_pending,
        "and the wait now belongs to the replacement request"
    );

    shell.dispatch(
        &mut session,
        reply(minutes(15, 60), OhlcvSlice::Last { complete: true }),
        now,
    );
    assert_eq!(
        shell.prefixes,
        [0, 45],
        "the fresh answer is the whole prefix, not an addition to the old"
    );
}

/// MetaTrader narrows into serving candles after the bridge says hello, so a
/// pane that polled early was told nothing was held. The rising edge asks
/// once, and an empty answer ends the wait without a fabricated prefix.
#[test]
fn a_rising_candle_capability_asks_once_and_an_empty_answer_ends_the_wait() {
    let mut session = TabSession::new();
    let mut shell = Shell::new(&[None, Some(MINUTE)]);
    shell.capabilities.ohlcv_history = false;
    poll(&mut shell, &mut session);
    assert!(
        candle_asks(&shell).is_empty(),
        "a feed that says it serves no candles is not asked"
    );
    assert!(shell.waits.is_empty(), "and no wait starts on it");

    shell.capabilities.ohlcv_history = true;
    poll(&mut shell, &mut session);
    poll(&mut shell, &mut session);
    assert_eq!(candle_asks(&shell).len(), 1, "the rising edge asks once");

    let empty = OhlcvSlice::Last { complete: true };
    answer(&mut shell, &mut session, MINUTE, Vec::new(), empty);
    assert!(
        !session.snapshot().candles_pending,
        "an empty reply is a complete answer, and ends the wait"
    );
    assert_eq!(
        shell.waits.last(),
        Some(&(Wait::VenueCandles, WaitChange::End))
    );
    assert_eq!(
        shell.prefixes,
        [0, 0],
        "no prefix rather than a fabricated one"
    );
    poll(&mut shell, &mut session);
    poll(&mut shell, &mut session);
    assert_eq!(candle_asks(&shell).len(), 1, "and the tab stops asking");
}

/// A push feed re-answers: an empty block, then a real one on a reconnect,
/// then a longer one. The capability rose once and stays, so only the
/// generation says the answer changed, and each new one replaces the block
/// the tab holds.
#[test]
fn a_new_candle_generation_asks_again_and_replaces_the_held_block() {
    let mut session = TabSession::new();
    let mut shell = Shell::new(&[None, Some(MINUTE)]);
    shell.capabilities.ohlcv_generation = 1;
    poll(&mut shell, &mut session);
    assert_eq!(candle_asks(&shell).len(), 1, "generation 1 is asked");

    let complete = OhlcvSlice::Last { complete: true };
    answer(&mut shell, &mut session, MINUTE, Vec::new(), complete);
    poll(&mut shell, &mut session);
    assert_eq!(shell.prefixes, [0, 0]);
    assert_eq!(
        candle_asks(&shell).len(),
        1,
        "an answered request is not repeated on its own"
    );

    shell.capabilities.ohlcv_generation = 2;
    poll(&mut shell, &mut session);
    assert_eq!(
        candle_asks(&shell).len(),
        2,
        "a new generation is a new answer, and is asked for"
    );
    let short = OhlcvSlice::Last { complete: false };
    answer(
        &mut shell,
        &mut session,
        MINUTE,
        minutes_before(20 * DAY, 30),
        short,
    );
    assert_eq!(shell.prefixes, [0, 30], "the block it carried is installed");
    assert!(
        !session.snapshot().candles_pending,
        "a short answer is still an answer, and ends the wait"
    );

    shell.capabilities.ohlcv_generation = 3;
    poll(&mut shell, &mut session);
    assert_eq!(
        candle_asks(&shell).len(),
        3,
        "the tab asks again rather than keeping the block it has"
    );
    answer(
        &mut shell,
        &mut session,
        MINUTE,
        minutes_before(20 * DAY, 90),
        complete,
    );
    assert_eq!(
        shell.prefixes,
        [0, 90],
        "the longer block replaces the shorter"
    );
    assert_eq!(session.venue_candles_held(), 90);
}

#[test]
fn load_older_candles_says_why_it_cannot_and_reaches_behind_the_oldest_when_it_can() {
    let mut session = TabSession::new();
    let mut shell = Shell::new(&[Some(5 * MINUTE)]);
    let now = Instant::now();
    shell.dispatch(&mut session, Act::LoadOlderCandles { tab_id: TAB }, now);
    assert_eq!(
        shell.refusals,
        [Refusal::OlderCandles(OlderCandles::NotArrivedYet)]
    );
    shell.dispatch(&mut session, Act::PollCandles { tab_id: TAB }, now);
    let oldest = 19 * DAY;
    shell.dispatch(
        &mut session,
        Act::CandleReply {
            tab_id: TAB,
            interval_ms: quantick_sources::ohlcv::OHLCV_BASE_INTERVAL_MS,
            bars: vec![candle(oldest)],
            slice: OhlcvSlice::Last { complete: true },
        },
        now,
    );
    shell.dispatch(&mut session, Act::LoadOlderCandles { tab_id: TAB }, now);
    let Some(FeedRequest::Candles { ask, purpose, .. }) = shell.sent.last() else {
        panic!("an older request went out");
    };
    assert_eq!(ask.before_ms, Some(oldest - 1));
    assert_eq!(*purpose, CandlePurpose::Older { oldest_ms: oldest });
    // The venue re-sends what is held: nothing older, so the record starts.
    shell.dispatch(
        &mut session,
        Act::CandleReply {
            tab_id: TAB,
            interval_ms: quantick_sources::ohlcv::OHLCV_BASE_INTERVAL_MS,
            bars: vec![candle(oldest)],
            slice: OhlcvSlice::Last { complete: true },
        },
        now,
    );
    assert!(session.snapshot().older_exhausted);
    assert_eq!(
        session.older_candles(shell.capabilities, &[time_pane(5 * MINUTE)]),
        OlderCandles::RecordStartsHere
    );
}

/// A pane cut at `interval_ms`, as `older_candles` reads it.
fn time_pane(interval_ms: i64) -> PaneView<'static> {
    PaneView {
        interval_ms: Some(interval_ms),
        first_print_open_ms: None,
        first_bar: None,
        partial: None,
        rebuild_pending: false,
        rebuild_failed: false,
        first_visible_slot: None,
    }
}

/// The venue answers the request out with `bars` at `interval_ms`.
fn answer(
    shell: &mut Shell,
    session: &mut TabSession,
    interval_ms: i64,
    bars: Vec<Bar>,
    slice: OhlcvSlice,
) {
    let reply = Act::CandleReply {
        tab_id: TAB,
        interval_ms,
        bars,
        slice,
    };
    shell.dispatch(session, reply, Instant::now());
}

fn poll(shell: &mut Shell, session: &mut TabSession) {
    shell.dispatch(session, Act::PollCandles { tab_id: TAB }, Instant::now());
}

/// `count` minute candles ending at `end_ms`.
fn minutes_before(end_ms: i64, count: i64) -> Vec<Bar> {
    (1..=count)
        .rev()
        .map(|back| candle(end_ms - back * MINUTE))
        .collect()
}

/// Every candle request sent, as `(interval_ms, span_ms, slice_ms)`.
fn candle_asks(shell: &Shell) -> Vec<(i64, i64, Option<i64>)> {
    let asks = shell.sent.iter().filter_map(|request| match request {
        FeedRequest::Candles { ask, .. } => Some((ask.interval_ms, ask.span_ms, ask.slice_ms)),
        _ => None,
    });
    asks.collect()
}

/// A stack cut only at a day or longer — a pane restored on 1mo or moved to
/// 1w — asks for years of days from its very first request, in one
/// unsliced reply: never a week of minutes thrown away a frame later.
#[test]
fn a_calendar_stack_asks_for_years_of_days_from_its_first_request() {
    use quantick_engine::time_bucket::{CALENDAR_MONTH_MS, WEEK_MS};
    use quantick_sources::ohlcv::{DAILY_HISTORY_SPAN_MS, OHLCV_DAILY_INTERVAL_MS};
    for interval_ms in [CALENDAR_MONTH_MS, WEEK_MS] {
        let mut session = TabSession::new();
        let mut shell = Shell::new(&[Some(interval_ms)]);
        poll(&mut shell, &mut session);
        assert_eq!(
            candle_asks(&shell),
            [(OHLCV_DAILY_INTERVAL_MS, DAILY_HISTORY_SPAN_MS, None)],
            "{interval_ms}"
        );
    }
}

/// A *load older* answered short — a failed fetch, a venue that stopped
/// answering — says nothing about where the record starts, and one at an
/// interval the panes cannot fold from is refused: either way the history
/// already paged in stands and the reach is still offered.
#[test]
fn an_older_reply_cut_short_or_unfoldable_keeps_the_reach_and_the_history() {
    use quantick_sources::ohlcv::OHLCV_BASE_INTERVAL_MS;
    let rows = [
        (
            "short",
            OHLCV_BASE_INTERVAL_MS,
            OhlcvSlice::Last { complete: false },
        ),
        (
            "5m candles",
            5 * MINUTE,
            OhlcvSlice::Last { complete: true },
        ),
    ];
    for (row, interval_ms, slice) in rows {
        let mut session = TabSession::new();
        let mut shell = Shell::new(&[Some(5 * MINUTE)]);
        poll(&mut shell, &mut session);
        let opening = minutes_before(19 * DAY + 100 * MINUTE, 100);
        let whole = OhlcvSlice::Last { complete: true };
        answer(
            &mut shell,
            &mut session,
            OHLCV_BASE_INTERVAL_MS,
            opening,
            whole,
        );
        shell.dispatch(
            &mut session,
            Act::LoadOlderCandles { tab_id: TAB },
            Instant::now(),
        );
        let older = if slice == whole {
            minutes_before(19 * DAY, 80)
        } else {
            Vec::new()
        };
        answer(&mut shell, &mut session, interval_ms, older, slice);
        assert_eq!(session.venue_candles_held(), 100, "{row}");
        assert_eq!(
            session.older_candles(shell.capabilities, &[time_pane(5 * MINUTE)]),
            OlderCandles::Available,
            "{row}: a reason to try again, not to stop offering"
        );
        let asked = shell.sent.len();
        shell.dispatch(
            &mut session,
            Act::LoadOlderCandles { tab_id: TAB },
            Instant::now(),
        );
        assert_eq!(shell.sent.len(), asked + 1, "{row}: a press really asks");
    }
}

#[test]
fn a_tick_chart_wants_no_candles_until_the_lead_in_is_asked_for() {
    let mut session = TabSession::new();
    let mut shell = Shell::new(&[None]);
    let now = Instant::now();
    shell.dispatch(&mut session, Act::PollCandles { tab_id: TAB }, now);
    assert!(shell.sent.is_empty());
    let policy = HistoryPolicy {
        progressive: false,
        venue_lead_in: true,
        frame: HistoryFrame::default(),
    };
    shell.dispatch(&mut session, Act::MirrorPolicy(policy), now);
    shell.dispatch(&mut session, Act::PollCandles { tab_id: TAB }, now);
    assert_eq!(shell.sent.len(), 1);
}

#[test]
fn a_market_switch_forgets_the_candles_and_the_run() {
    let mut session = TabSession::new();
    let mut shell = Shell::new(&[Some(5 * MINUTE)]);
    let now = Instant::now();
    shell.dispatch(&mut session, Act::PollCandles { tab_id: TAB }, now);
    shell.dispatch(
        &mut session,
        Act::CandleReply {
            tab_id: TAB,
            interval_ms: quantick_sources::ohlcv::OHLCV_BASE_INTERVAL_MS,
            bars: vec![candle(19 * DAY)],
            slice: OhlcvSlice::Last { complete: true },
        },
        now,
    );
    shell.dispatch(&mut session, Act::PressHistory(YESTERDAY), now);
    shell.dispatch(
        &mut session,
        Act::Attach {
            keep_timeline: true,
        },
        now,
    );
    assert_eq!(session.venue_candles_held(), 1, "a reconnect keeps them");
    assert_eq!(session.history_status(), RunStatus::Idle);
    shell.dispatch(
        &mut session,
        Act::Attach {
            keep_timeline: false,
        },
        now,
    );
    assert_eq!(session.venue_candles_held(), 0);
    assert!(!session.holds_venue_candles());
    assert_eq!(shell.prefixes, [0]);
    assert_eq!(
        shell.waits.last(),
        Some(&(Wait::VenueCandles, WaitChange::Clear))
    );
}

#[test]
fn the_trail_records_each_decision_in_order_and_stays_bounded() {
    let mut session = TabSession::new();
    let mut shell = Shell::new(&[None]);
    let now = Instant::now();
    shell.dispatch(&mut session, Act::PressHistory(YESTERDAY), now);
    let trail = session.drain_events();
    assert!(matches!(
        trail.as_slice(),
        [
            SessionEvent::Pressed {
                press: Press::Start,
                ..
            },
            SessionEvent::Asked(FeedRequest::OlderTrades { .. })
        ]
    ));
    assert!(session.drain_events().is_empty(), "drained once");
    for _ in 0..MAX_RETAINED_EVENTS + 10 {
        shell.dispatch(&mut session, Act::RaiseNote("n".to_owned()), now);
    }
    assert_eq!(session.drain_events().len(), MAX_RETAINED_EVENTS);
}

#[test]
fn a_page_under_the_resume_floor_is_the_reply_only_while_one_is_owed() {
    let mut session = TabSession::new();
    let mut shell = Shell::new(&[None]);
    let page = [trade(10)];
    assert!(!session.answers_run(&page, Some(20)), "nothing was asked");
    shell.dispatch(&mut session, Act::PressHistory(YESTERDAY), Instant::now());
    assert!(session.answers_run(&page, Some(20)), "older than the chart");
    assert!(session.answers_run(&[], Some(20)), "an empty page");
    assert!(session.answers_run(&page, None), "an empty chart");
    assert!(
        !session.answers_run(&[trade(30)], Some(20)),
        "the live edge replayed"
    );
}

/// A progressive answer installs each slice as it lands, older ones in
/// front; the wait ends only on the closing slice and nothing is asked again.
#[test]
fn progressive_slices_grow_the_prefix_and_the_wait_ends_on_the_last() {
    use quantick_sources::ohlcv::OHLCV_BASE_INTERVAL_MS;
    let mut session = TabSession::new();
    let mut shell = Shell::new(&[Some(MINUTE)]);
    poll(&mut shell, &mut session);
    let asked = shell.sent.len();
    let last = OhlcvSlice::Last { complete: true };
    for (index, slice) in [OhlcvSlice::More, OhlcvSlice::More, last]
        .into_iter()
        .enumerate()
    {
        let newest = 20 * DAY - index as i64 * 20 * MINUTE;
        let bars = minutes_before(newest, 20);
        answer(
            &mut shell,
            &mut session,
            OHLCV_BASE_INTERVAL_MS,
            bars,
            slice,
        );
        assert_eq!(shell.prefixes, [20 * (index + 1)], "slice {index}");
        let waiting = shell.waits.last() == Some(&(Wait::VenueCandles, WaitChange::Begin));
        assert_eq!(waiting, slice != last, "slice {index}: the wait");
    }
    poll(&mut shell, &mut session);
    assert_eq!(shell.sent.len(), asked, "a finished run is not asked again");
}

/// A pane switched from ticks to time starts asking the venue: the tick pane
/// asked for nothing, the time pane it becomes asks once.
#[test]
fn a_pane_switched_from_ticks_to_time_asks_the_venue() {
    let mut session = TabSession::new();
    let mut shell = Shell::new(&[None]);
    poll(&mut shell, &mut session);
    assert!(shell.sent.is_empty(), "a tick pane asks nothing");
    shell.intervals[0] = Some(MINUTE);
    shell.dispatch(&mut session, Act::Refold, Instant::now());
    poll(&mut shell, &mut session);
    assert_eq!(shell.sent.len(), 1, "the time pane it became asks once");
}

/// A timeframe change refolds the minutes already held without asking the
/// venue; an interval no whole number of minutes makes takes the prefix away
/// rather than approximating, a foldable one brings it back, and a pane that
/// stops cutting by time carries none.
#[test]
fn an_interval_change_refolds_the_held_minutes_without_asking() {
    use quantick_sources::ohlcv::OHLCV_BASE_INTERVAL_MS;
    let mut session = TabSession::new();
    let mut shell = Shell::new(&[Some(MINUTE)]);
    poll(&mut shell, &mut session);
    let held = minutes_before(20 * DAY, 120);
    let whole = OhlcvSlice::Last { complete: true };
    answer(
        &mut shell,
        &mut session,
        OHLCV_BASE_INTERVAL_MS,
        held,
        whole,
    );
    assert_eq!(shell.prefixes, [120]);
    let asked = shell.sent.len();
    let rows = [
        (Some(5 * MINUTE), 24),
        (Some(90_000), 0),
        (Some(5 * MINUTE), 24),
        (None, 0),
    ];
    for (interval_ms, prefix) in rows {
        shell.intervals[0] = interval_ms;
        shell.dispatch(&mut session, Act::Refold, Instant::now());
        poll(&mut shell, &mut session);
        assert_eq!(shell.prefixes, [prefix], "{interval_ms:?}");
    }
    assert_eq!(shell.sent.len(), asked, "the venue was not asked again");
}
