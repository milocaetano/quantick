use super::*;
use crate::loading::LoadingTracker;
use quantick_engine::bar_registry::definitions::TICK;

const FEED: &str = "Binance";
const LOST: &str = "book lost · if it stays, open this market in a new tab";

struct Run {
    tracker: ConnectionTracker,
    jobs: LoadingTracker,
    now: i64,
    attached: i64,
    timeline: u64,
    transport: Transport,
    verdict: Verdict<'static>,
    trades: u64,
    has_transport: bool,
    empty_pane: bool,
    any_bars: bool,
    flow_bars: bool,
    symbol: &'static str,
    book: Book,
}

impl Run {
    fn seam(&self) -> Option<String> {
        self.tracker.seam_line("WIN", self.now)
    }

    fn new() -> Self {
        let mut run = Self {
            tracker: ConnectionTracker::new(),
            jobs: LoadingTracker::new(),
            now: 1_000_000,
            attached: 1_000_000,
            timeline: 0,
            transport: Transport::Connecting,
            verdict: Verdict::None,
            trades: 0,
            has_transport: true,
            empty_pane: true,
            any_bars: false,
            flow_bars: false,
            symbol: "DOGEUSDT",
            book: Book::Off,
        };
        run.step(0);
        run
    }

    fn step(&mut self, ms: i64) {
        self.now += ms;
        self.tracker.observe(
            &ConnectionFacts {
                now_ms: self.now,
                symbol: self.symbol,
                attached_ms: self.attached,
                timeline_generation: self.timeline,
                has_transport: self.has_transport,
                transport: self.transport,
                verdict: self.verdict,
                live_trades: self.trades,
                empty_pane: self.empty_pane,
                any_bars: self.any_bars,
                flow_bars: self.flow_bars,
                book: self.book,
                fraction: None,
            },
            &self.jobs,
        );
    }

    /// A respawn: what a press on Reconnect does to the session.
    fn press(&mut self) {
        self.attached = self.now;
        self.transport = Transport::Connecting;
        self.verdict = Verdict::None;
    }

    /// A new session on an empty timeline: a reload, a same-symbol feed
    /// switch, a replay opening.
    fn rebuild(&mut self) {
        self.press();
        self.timeline += 1;
        self.empty_pane = true;
        self.any_bars = false;
        self.flow_bars = false;
    }

    fn link(&self) -> Link {
        self.tracker.state().link
    }

    fn word(&self) -> Option<&'static str> {
        self.tracker.status_word(self.now).map(|word| word.word)
    }

    fn overlay(&self) -> Option<OverlayWords> {
        self.tracker.overlay(FEED, self.now)
    }

    fn pulsing(&self) -> bool {
        self.tracker
            .status_word(self.now)
            .is_some_and(|word| word.pulses)
    }

    /// Into the latch, on a tape with nothing on it.
    fn offline(&mut self) {
        self.transport = Transport::Reconnecting;
        self.verdict = FAILED;
        self.step(OVERLAY_DELAY_MS);
        assert_eq!(self.link(), Link::Offline);
    }

    fn connected(&mut self) {
        self.transport = Transport::Connected;
        self.verdict = Verdict::None;
        self.empty_pane = false;
        self.any_bars = true;
        self.step(0);
    }
}

const FAILED: Verdict<'static> = Verdict::Failed {
    provider_says: None,
};

fn facts(transport: Transport) -> LinkFacts {
    LinkFacts {
        has_transport: true,
        transport,
        failed: false,
        quiet: false,
        data_flowing: false,
        report_superseded: false,
        press_holding: false,
        connected_held: false,
    }
}

/// Each transition of the pure decision, the one the words come from.
#[test]
fn the_link_decision_table() {
    let trying = facts(Transport::Reconnecting);
    assert_eq!(next_link(Link::Live, trying), Link::Attempting);
    assert_eq!(next_link(Link::Attempting, trying), Link::Attempting);
    assert_eq!(
        next_link(
            Link::Attempting,
            LinkFacts {
                failed: true,
                ..trying
            }
        ),
        Link::Offline
    );
    assert_eq!(next_link(Link::Offline, trying), Link::Offline, "the latch");
    assert_eq!(
        next_link(Link::Offline, facts(Transport::Connecting)),
        Link::Offline,
        "whichever way the retry loop reports itself"
    );
    assert_eq!(
        next_link(
            Link::Offline,
            LinkFacts {
                data_flowing: true,
                ..trying
            }
        ),
        Link::Live,
        "data leaves the latch"
    );
    assert_eq!(
        next_link(
            Link::Offline,
            LinkFacts {
                data_flowing: true,
                failed: true,
                ..trying
            }
        ),
        Link::Live,
        "data outranks a report still standing"
    );
    assert_eq!(
        next_link(
            Link::Live,
            LinkFacts {
                report_superseded: true,
                ..trying
            }
        ),
        Link::Live,
        "an answered report stays answered through a gap"
    );
    assert_eq!(
        next_link(Link::Offline, facts(Transport::Connected)),
        Link::Offline,
        "landing alone does not clear the latch"
    );
    let held = LinkFacts {
        connected_held: true,
        ..facts(Transport::Connected)
    };
    assert_eq!(
        next_link(Link::Offline, held),
        Link::Live,
        "staying up does"
    );
    assert_eq!(
        next_link(
            Link::Offline,
            LinkFacts {
                quiet: true,
                ..held
            }
        ),
        Link::Quiet,
        "and a closed market reaches its true word"
    );
    assert_eq!(
        next_link(
            Link::Offline,
            LinkFacts {
                quiet: true,
                ..facts(Transport::Connected)
            }
        ),
        Link::Offline,
        "quiet does not jump the hold"
    );
    assert_eq!(
        next_link(
            Link::Offline,
            LinkFacts {
                press_holding: true,
                failed: true,
                ..trying
            }
        ),
        Link::Attempting,
        "a press is shown, however fast it fails"
    );
    assert_eq!(
        next_link(
            Link::Live,
            LinkFacts {
                quiet: true,
                ..facts(Transport::Connected)
            }
        ),
        Link::Quiet
    );
    assert_eq!(
        next_link(
            Link::Offline,
            LinkFacts {
                has_transport: false,
                failed: true,
                ..trying
            }
        ),
        Link::NoTransport,
        "a source with no transport is never offline"
    );
}

/// The no-bounce rule: a provider that says Attention, then Working, then
/// Attention on every retry tick leaves one word on screen.
#[test]
fn automatic_retries_do_not_bounce_the_words() {
    let mut run = Run::new();
    run.transport = Transport::Reconnecting;
    run.verdict = FAILED;
    run.step(100);
    let offline_title = run.tracker.status_word(run.now).expect("a word").word;
    assert_eq!(offline_title, "offline");
    for tick in 0..50 {
        run.verdict = if tick % 2 == 0 { Verdict::None } else { FAILED };
        run.transport = match tick % 3 {
            0 => Transport::Connecting,
            1 => Transport::Reconnecting,
            _ => Transport::Connected,
        };
        run.step(1_700);
        assert_eq!(run.link(), Link::Offline, "tick {tick}");
        assert_eq!(run.word(), Some("offline"), "tick {tick}");
        assert_eq!(run.tracker.state().feed, Stream::Idle, "tick {tick}");
        assert!(!run.pulsing(), "offline does not move");
    }
}

/// A feed that lands and drops inside the hold never leaves the latch, and
/// the first stretch that outlasts the hold does: to its true word.
#[test]
fn a_flapping_feed_stays_offline_until_the_transport_holds() {
    let mut run = Run::new();
    run.offline();
    run.verdict = Verdict::None;
    for _ in 0..5 {
        run.transport = Transport::Connected;
        run.step(0);
        run.step(CONNECTED_HOLD_MS - 1);
        assert_eq!(run.link(), Link::Offline);
        run.transport = Transport::Reconnecting;
        run.step(1);
        assert_eq!(run.link(), Link::Offline);
    }
    run.transport = Transport::Connected;
    run.verdict = Verdict::Quiet;
    run.step(0);
    run.step(CONNECTED_HOLD_MS);
    assert_eq!(run.link(), Link::Quiet);
    assert_eq!(run.word(), Some("quiet"));
}

/// Prints under a report that still stands: the chart is being fed, for as
/// long as they keep coming, and the gaps between them do not bounce it.
#[test]
fn prints_outrank_a_standing_attention() {
    let mut run = Run::new();
    run.verdict = Verdict::Failed {
        provider_says: Some("MetaTrader 5 is closed"),
    };
    run.step(OVERLAY_DELAY_MS);
    assert_eq!(run.link(), Link::Offline);
    run.trades = 1;
    run.step(10);
    assert_eq!(run.link(), Link::Live);
    for _ in 0..3 {
        run.step(DATA_FLOWING_MS - 1);
        assert_eq!(run.link(), Link::Live, "a gap is not an outage");
        run.trades += 1;
        run.step(1);
        assert_eq!(run.link(), Link::Live);
    }
}

fn thin_tape_stays_live(run: &mut Run) {
    for gap in [3_000, 5_000, 4_000, 3_500, 5_000] {
        for _ in 0..gap / 250 {
            run.step(250);
            assert_eq!(run.link(), Link::Live, "a {gap} ms gap");
            assert_eq!(run.word(), Some("live"), "a {gap} ms gap");
        }
        run.trades += 1;
        run.step(0);
        assert_eq!(run.link(), Link::Live);
    }
}

/// The gaps of a thin tape run past [`DATA_FLOWING_MS`]. The first print
/// answers the report, and from there only a new report can speak: not the
/// gap, on a transport reported up or still reported down.
#[test]
fn a_thin_tape_does_not_bounce_under_a_report_it_answered() {
    for transport in [
        Transport::Connected,
        Transport::Connecting,
        Transport::Reconnecting,
    ] {
        let mut run = Run::new();
        run.transport = transport;
        run.verdict = Verdict::Failed {
            provider_says: Some("MetaTrader 5 is closed"),
        };
        run.step(OVERLAY_DELAY_MS);
        assert_eq!(run.link(), Link::Offline);
        run.trades = 1;
        run.step(1);
        thin_tape_stays_live(&mut run);

        // A stall's inferred report is answered the same way.
        run.verdict = Verdict::None;
        run.step(1);
        run.verdict = FAILED;
        run.trades += 1;
        run.step(1);
        run.step(DATA_FLOWING_MS);
        assert_eq!(run.link(), Link::Offline, "a new report latches");
        run.trades += 1;
        run.step(1);
        thin_tape_stays_live(&mut run);
    }
}

/// An offline link does not refresh its own age, whatever the transport
/// claims while the latch holds.
#[test]
fn offline_freezes_the_last_connected_age() {
    let mut run = Run::new();
    run.transport = Transport::Connected;
    run.verdict = FAILED;
    run.step(OVERLAY_DELAY_MS);
    assert_eq!(run.link(), Link::Offline);
    assert_eq!(run.tracker.state().last_connected_at, None, "never was");

    let mut run = Run::new();
    run.transport = Transport::Connected;
    run.step(1);
    let before = run.tracker.state().last_connected_at;
    assert!(before.is_some());
    run.verdict = FAILED;
    run.step(1);
    assert_eq!(run.link(), Link::Offline);
    run.step(CONNECTED_HOLD_MS / 2);
    assert_eq!(run.tracker.state().last_connected_at, before);
}

/// A print answers a report for a while, not for ever: a feed that died
/// after it must not read `live` over a frozen chart.
#[test]
fn a_long_silence_under_an_answered_report_is_offline_again() {
    for transport in [Transport::Connected, Transport::Reconnecting] {
        let mut run = Run::new();
        run.transport = transport;
        run.verdict = Verdict::Failed {
            provider_says: Some("MetaTrader 5 is closed"),
        };
        run.step(OVERLAY_DELAY_MS);
        run.trades = 1;
        run.step(1);
        run.step(REPORT_ANSWER_MS - 1);
        assert_eq!(run.link(), Link::Live, "still answered");
        run.step(1);
        assert_eq!(run.link(), Link::Offline, "the silence outlived the answer");
        run.trades += 1;
        run.step(1);
        assert_eq!(run.link(), Link::Live, "a print answers it again");
    }
}

/// Another report is news, and so is the same words again after they
/// stopped standing. A print sharing the report's first frame answers
/// nothing: it came before the report, as far as anyone can tell.
#[test]
fn a_new_notice_latches_again_after_prints_answered_the_last() {
    const CLOSED: Verdict<'static> = Verdict::Failed {
        provider_says: Some("MetaTrader 5 is closed"),
    };
    const REFUSED: Verdict<'static> = Verdict::Failed {
        provider_says: Some("The bridge refused"),
    };
    let mut run = Run::new();
    run.verdict = CLOSED;
    run.step(1);
    run.trades = 1;
    run.step(1);
    run.step(DATA_FLOWING_MS);
    assert_eq!(run.link(), Link::Live, "answered");

    run.verdict = REFUSED;
    run.step(1);
    assert_eq!(run.link(), Link::Offline, "another report");
    run.trades += 1;
    run.step(1);
    run.step(DATA_FLOWING_MS);
    assert_eq!(run.link(), Link::Live, "answered in turn");

    run.verdict = Verdict::None;
    run.step(1);
    run.verdict = REFUSED;
    run.step(1);
    assert_eq!(run.link(), Link::Offline, "the same words, said again");

    run.verdict = CLOSED;
    run.trades += 1;
    run.step(1);
    assert_eq!(run.link(), Link::Live, "the print itself still counts");
    run.step(DATA_FLOWING_MS);
    assert_eq!(run.link(), Link::Offline, "but it answered nothing");
}

/// The suffix is inferred from the transport, so it steps aside whenever the
/// provider has given its own reason, and stays aside through the retry
/// loop's notices.
#[test]
fn retrying_is_never_claimed_beside_a_provider_report() {
    let mut run = Run::new();
    run.transport = Transport::Reconnecting;
    run.verdict = Verdict::Failed {
        provider_says: Some("Start the bridge by hand"),
    };
    run.step(OVERLAY_DELAY_MS);
    assert_eq!(run.overlay().expect("up").meta, "Start the bridge by hand");
    run.verdict = Verdict::None;
    run.step(100);
    assert_eq!(run.overlay().expect("up").meta, "Start the bridge by hand");
}

/// Exactly one Reconnect on screen, wherever there is room for it.
#[test]
fn the_status_bar_takes_reconnect_when_the_overlay_has_no_room() {
    let mut run = Run::new();
    run.offline();
    let offers = |run: &Run| {
        (
            run.overlay().expect("up").reconnect,
            run.tracker.status_word(run.now).expect("a word").reconnect,
        )
    };
    assert_eq!(offers(&run), (true, false));
    run.tracker.set_overlay_control_fits(false);
    assert_eq!(offers(&run), (false, true));
}

/// The seam's line is the overlay's headline, on the two links it stands for.
#[test]
fn the_seam_says_the_overlays_headline_and_only_when_closed() {
    let mut run = Run::new();
    assert_eq!(run.seam(), None, "still attempting");
    run.offline();
    assert_eq!(run.seam().as_deref(), Some("No connection to WIN"));
    let mut run = Run::new();
    run.transport = Transport::Connected;
    run.verdict = Verdict::Quiet;
    run.step(1);
    assert_eq!(run.seam().as_deref(), Some("No trades on WIN"));
    run.verdict = Verdict::None;
    run.step(1);
    assert_eq!(run.seam(), None, "live");
}

/// A transport blip under a quiet tape keeps the seam's words and its held
/// window; under a live one it leaves the window alone. Standing, it is spoken.
#[test]
fn a_blip_neither_blinks_the_seam_nor_rewinds_a_live_tape() {
    let held = |run: &Run| {
        let mut state = crate::state::ChartState::new(TICK.of(100));
        state.ingest_live(&quantick_engine::Trade {
            agg_id: 1,
            timestamp_ms: 100_000,
            price: 100.into(),
            quantity: 1.into(),
            side: quantick_engine::Side::Buy,
        });
        let spoken = run.tracker.spoken_link(run.now);
        crate::market_fold::tape_hold(spoken, &state, || 15_000).is_some()
    };
    let mut run = Run::new();
    run.transport = Transport::Connected;
    run.verdict = Verdict::Quiet;
    run.step(1);
    assert!(held(&run));
    run.transport = Transport::Reconnecting;
    run.verdict = Verdict::None;
    run.step(0);
    run.step(BLIP_MS - 1);
    assert_eq!(run.link(), Link::Attempting);
    assert_eq!(run.seam().as_deref(), Some("No trades on WIN"), "the blip");
    assert!(held(&run));
    run.step(1);
    assert_eq!(run.seam(), None, "standing, nothing to say");
    assert!(held(&run));

    let mut run = Run::new();
    run.transport = Transport::Connected;
    run.step(1);
    assert_eq!(run.link(), Link::Live);
    assert!(!held(&run));
    run.transport = Transport::Reconnecting;
    run.step(0);
    run.step(BLIP_MS - 1);
    assert_eq!(run.link(), Link::Attempting);
    assert!(!held(&run), "a live tape's window is untouched");
    run.step(1);
    assert!(held(&run), "standing, nothing is coming");
}

/// A first attempt has no live print that stopped, so the seam has nothing to
/// mark however long it takes; one after a failure or a lost link keeps it.
#[test]
fn a_first_attempt_reads_live_to_the_seam_and_a_retry_does_not() {
    let seam = |run: &Run| run.tracker.seam_link(run.now);
    let mut run = Run::new();
    assert_eq!(run.tracker.spoken_link(run.now), None);
    assert_eq!(seam(&run), Some(Link::Live));
    run.step(BLIP_MS);
    assert_eq!(seam(&run), Some(Link::Live), "a slow first connection");
    run.press();
    run.step(0);
    run.connected();
    assert_eq!(run.link(), Link::Attempting, "the press holds the word");
    assert_eq!(seam(&run), Some(Link::Live), "pressed, then connected");
    run.offline();
    assert_eq!(seam(&run), Some(Link::Offline));
    run.press();
    run.step(0);
    assert_ne!(seam(&run), Some(Link::Live), "the first one failed");
}

/// A tab nobody is looking at is judged once a second, not once a frame.
#[test]
fn a_background_tab_is_observed_once_a_second() {
    let mut run = Run::new();
    assert!(ConnectionTracker::new().background_due(run.now));
    assert!(!run.tracker.background_due(run.now));
    assert!(
        !run.tracker
            .background_due(run.now + BACKGROUND_OBSERVE_MS - 1)
    );
    assert!(run.tracker.background_due(run.now + BACKGROUND_OBSERVE_MS));
    run.step(BACKGROUND_OBSERVE_MS);
    assert!(!run.tracker.background_due(run.now));
}

/// A blip shorter than the tier shows nothing anywhere: no chip, no word
/// change, on a chart with bars.
#[test]
fn a_short_blip_shows_nothing() {
    let mut run = Run::new();
    run.step(BLIP_MS);
    run.connected();
    assert_eq!(run.word(), Some("live"));
    assert_eq!(run.tracker.chip(), None, "all well, nothing drawn");
    run.transport = Transport::Reconnecting;
    for _ in 0..4 {
        run.step(BLIP_MS / 4 - 1);
        assert_eq!(run.word(), Some("live"));
        assert_eq!(run.tracker.chip(), None);
        assert!(!run.pulsing());
    }
    run.transport = Transport::Connected;
    run.step(10);
    assert_eq!(run.word(), Some("live"));
    // The same drop, standing past the tier, is spoken.
    run.transport = Transport::Reconnecting;
    run.step(10);
    run.step(BLIP_MS);
    let word = run.tracker.status_word(run.now).expect("a word");
    assert_eq!(word.word, "reconnecting");
    assert!(word.pulses);
    assert_eq!(run.tracker.state().feed, Stream::Connecting);
    let dots = run.tracker.chip().expect("the chip is up");
    assert_eq!(dots[0].look, DotLook::Pulsing);
    assert_eq!(dots[0].hover, "feed connecting");
}

/// A session opening says nothing for its first moments, so a launch that
/// lands in a second has never mentioned the connection at all.
#[test]
fn a_session_that_lands_quickly_never_mentions_the_connection() {
    let mut run = Run::new();
    assert_eq!(run.word(), None);
    assert_eq!(run.tracker.chip(), None);
    assert_eq!(run.overlay(), None);
    run.step(BLIP_MS - 1);
    assert_eq!(run.word(), None);
    assert_eq!(run.tracker.chip(), None);
    assert_eq!(run.overlay(), None);
    run.connected();
    assert_eq!(run.word(), Some("live"));
}

/// The attempt's dots walk `.` `..` `...` and round again, so a trader
/// can see the attempt is alive without reading the logo.
#[test]
fn the_attempt_shows_it_is_alive_with_walking_dots() {
    let mut run = Run::new();
    run.step(OVERLAY_DELAY_MS);
    let mut seen = Vec::new();
    for _ in 0..6 {
        seen.push(run.overlay().expect("up").meta);
        run.step(ATTEMPT_DOT_MS);
    }
    let dots: Vec<&str> = seen
        .iter()
        .map(|meta| meta.trim_start_matches("Binance · attempting"))
        .collect();
    let next = |dots: &str| match dots {
        "." => "..",
        ".." => "...",
        _ => ".",
    };
    for pair in dots.windows(2) {
        assert_eq!(pair[1], next(pair[0]), "{dots:?}");
    }
}

#[test]
fn the_overlay_waits_two_seconds_and_says_what_is_true_in_each_state() {
    let mut run = Run::new();
    run.step(OVERLAY_DELAY_MS - 1);
    assert_eq!(run.overlay(), None);
    run.step(1);
    let words = run.overlay().expect("up");
    assert_eq!(words.verb, "Connecting to");
    assert!(
        words.meta.starts_with("Binance · attempting."),
        "{}",
        words.meta
    );
    assert!(!words.reconnect);

    run.verdict = FAILED;
    run.step(10);
    let words = run.overlay().expect("up");
    assert_eq!(words.verb, "No connection to");
    assert_eq!(
        words.meta,
        "Binance · never connected · retrying automatically"
    );
    assert!(words.reconnect);
    // The overlay's control is the one on offer: never both.
    let word = run.tracker.status_word(run.now).expect("a word");
    assert!(!word.reconnect && word.age.is_none());

    // Live with nothing: "connection" would be false.
    run.transport = Transport::Connected;
    run.verdict = Verdict::None;
    run.step(0);
    run.step(CONNECTED_HOLD_MS);
    let words = run.overlay().expect("up");
    assert_eq!(words.verb, "No trades yet on");
    assert_eq!(words.meta, "Binance · connected");
    assert!(!words.reconnect);

    // Quiet is not offline, and offers no Reconnect.
    run.verdict = Verdict::Quiet;
    run.step(10);
    let words = run.overlay().expect("up");
    assert_eq!(words.verb, "No trades on");
    assert_eq!(words.meta, "Binance connected · market may be closed");
    assert!(!words.reconnect);
    assert_eq!(run.word(), Some("quiet"));

    // Gone on the first bar.
    run.empty_pane = false;
    run.any_bars = true;
    run.step(1);
    assert_eq!(run.overlay(), None);
}

#[test]
fn a_lost_connection_is_dated_and_a_provider_reason_replaces_the_meta() {
    let mut run = Run::new();
    run.transport = Transport::Connected;
    run.step(5);
    run.transport = Transport::Reconnecting;
    run.verdict = FAILED;
    run.step(180_000);
    run.step(OVERLAY_DELAY_MS);
    assert_eq!(
        run.overlay().expect("up").meta,
        "Binance · last connected 3 min ago · retrying automatically"
    );
    run.verdict = Verdict::Failed {
        provider_says: Some("MetaTrader 5 is closed"),
    };
    run.step(1);
    assert_eq!(run.overlay().expect("up").meta, "MetaTrader 5 is closed");
}

/// Every surface keeps what a blip interrupted: the overlay does not flash
/// an attempt the status word and the chip are still keeping quiet about.
#[test]
fn a_blip_under_the_overlay_keeps_its_words() {
    let mut run = Run::new();
    run.transport = Transport::Connected;
    run.verdict = Verdict::Quiet;
    run.step(OVERLAY_DELAY_MS);
    assert_eq!(run.overlay().expect("up").verb, "No trades on");
    run.transport = Transport::Reconnecting;
    run.verdict = Verdict::None;
    run.step(0);
    run.step(BLIP_MS - 1);
    assert_eq!(run.link(), Link::Attempting);
    let words = run.overlay().expect("up");
    assert_eq!(words.verb, "No trades on", "the blip says nothing new");
    assert_eq!(run.word(), Some("quiet"));
    run.step(1);
    let words = run.overlay().expect("up");
    assert_eq!(words.verb, "Reconnecting to", "standing, it is spoken");
    assert_eq!(run.word(), Some("reconnecting"));
}

/// The overlay is about a tape with no market data at all. A time pane that
/// is only awaiting candles beside a working flow pane says nothing, and
/// neither does one after the tape has seen a print.
#[test]
fn only_a_tape_with_no_market_data_raises_the_overlay() {
    let mut run = Run::new();
    run.flow_bars = true;
    run.step(0);
    run.step(OVERLAY_DELAY_MS);
    assert_eq!(run.overlay(), None, "flow has bars");

    let mut run = Run::new();
    run.trades = 1;
    run.step(0);
    run.step(OVERLAY_DELAY_MS);
    assert_eq!(run.overlay(), None, "a print arrived");

    let mut run = Run::new();
    run.step(OVERLAY_DELAY_MS);
    assert!(run.overlay().is_some(), "nothing at all has arrived");
    run.flow_bars = true;
    run.step(1);
    assert_eq!(run.overlay(), None, "gone on the flow's first bar");
}

/// The canvas is one surface only while nothing at all is charted: a time
/// pane standing on venue candles keeps the panes, and the first bar or the
/// overlay going down hands the canvas back on that frame.
#[test]
fn the_overlay_owns_the_canvas_only_while_no_pane_has_bars() {
    let mut run = Run::new();
    assert!(!run.tracker.overlay_owns_canvas(), "not yet stood");
    run.offline();
    assert!(run.overlay().is_some());
    assert!(run.tracker.overlay_owns_canvas(), "nothing charted");

    run.any_bars = true;
    run.step(1);
    assert!(run.overlay().is_some(), "the flow tape is still empty");
    assert!(
        !run.tracker.overlay_owns_canvas(),
        "a pane with bars keeps the layout"
    );

    run.any_bars = false;
    run.step(1);
    assert!(run.tracker.overlay_owns_canvas());
    run.empty_pane = false;
    run.step(1);
    assert_eq!(run.overlay(), None);
    assert!(
        !run.tracker.overlay_owns_canvas(),
        "no overlay, no takeover"
    );
}

/// While a job reads data in, "no trades" would be a claim nobody has
/// checked: the slot speaks and the overlay stays down until it finishes.
/// The connection's own words stay true, so they stay up.
#[test]
fn a_running_job_silences_the_overlay_claims_about_trades() {
    let mut run = Run::new();
    run.transport = Transport::Connected;
    run.jobs.set_active(LoadingTask::History, true);
    run.step(0);
    run.step(OVERLAY_DELAY_MS);
    assert_eq!(run.link(), Link::Live);
    assert_eq!(run.overlay(), None, "not `No trades yet`");
    assert!(run.tracker.state().current_job.is_some(), "the slot speaks");
    run.verdict = Verdict::Quiet;
    run.step(1);
    assert_eq!(run.overlay(), None, "not `No trades`");
    run.has_transport = false;
    run.step(1);
    assert_eq!(run.overlay(), None, "not `0 trades`");
    run.jobs.set_active(LoadingTask::History, false);
    run.step(1);
    assert_eq!(run.overlay().expect("up").verb, "No data for");

    let mut run = Run::new();
    run.jobs.set_active(LoadingTask::History, true);
    run.step(OVERLAY_DELAY_MS);
    assert_eq!(run.overlay().expect("up").verb, "Connecting to");
}

/// A latch is about the symbol it fired on: the next one starts attempting,
/// settling first.
#[test]
fn a_new_symbol_does_not_inherit_offline() {
    let mut run = Run::new();
    run.offline();
    assert_eq!(run.word(), Some("offline"));
    run.symbol = "ETHUSDT";
    run.attached = run.now + 1;
    run.transport = Transport::Connecting;
    run.verdict = Verdict::None;
    run.step(1);
    assert_eq!(run.link(), Link::Attempting);
    assert_eq!(run.word(), None, "not a press: it settles");
    assert_eq!(run.overlay(), None);
    run.step(BLIP_MS);
    assert_eq!(run.overlay().expect("up").verb, "Connecting to");
}

/// A reload on the same symbol empties the chart, so the overlay is owed,
/// and it opens like any session: settling, then connecting, with no date
/// carried from the timeline that was thrown away.
#[test]
fn a_reload_on_the_same_symbol_starts_from_nothing() {
    let mut run = Run::new();
    run.connected();
    run.trades = 5;
    run.step(10);
    run.offline();
    assert!(run.tracker.state().last_data_at.is_some());

    run.rebuild();
    run.step(1);
    let state = run.tracker.state();
    assert_eq!(state.link, Link::Attempting);
    assert_eq!(state.last_data_at, None);
    assert_eq!(state.last_connected_at, None);
    assert_eq!(run.word(), None, "not a press: it settles");
    assert_eq!(run.overlay(), None);
    run.step(OVERLAY_DELAY_MS);
    assert_eq!(run.overlay().expect("up").verb, "Connecting to");
}

/// A same-symbol switch onto a venue that never connects says so: not
/// `reconnecting`, and no date from the venue it left.
#[test]
fn a_same_symbol_feed_switch_is_not_a_press_and_keeps_no_date() {
    let mut run = Run::new();
    run.connected();
    run.trades = 5;
    run.step(720_000);

    run.rebuild();
    run.step(1);
    assert!(!run.pulsing(), "not an attempt a hand asked for");
    run.verdict = FAILED;
    run.step(OVERLAY_DELAY_MS);
    let words = run.overlay().expect("up");
    assert_eq!(words.verb, "No connection to");
    assert_eq!(
        words.meta,
        "Binance · never connected · retrying automatically"
    );
}

/// A source rewinding resets the timeline with no new session: a replay's
/// seek, which the tracker must see as much as a respawn.
#[test]
fn a_reset_without_a_respawn_clears_the_data_facts() {
    let mut run = Run::new();
    run.connected();
    run.trades = 5;
    run.step(10);
    run.timeline += 1;
    run.empty_pane = true;
    run.any_bars = false;
    run.step(1);
    assert_eq!(run.tracker.state().last_data_at, None);
    run.step(OVERLAY_DELAY_MS);
    assert_eq!(run.overlay().expect("up").verb, "No trades yet on");
}

/// A Reconnect keeps the timeline, and so what the tracker knows about it,
/// and is still the hand-pressed attempt shown at once.
#[test]
fn a_true_reconnect_stays_a_press_and_keeps_its_facts() {
    let mut run = Run::new();
    run.connected();
    run.trades = 5;
    run.step(10);
    let before = run.tracker.state();
    assert!(before.last_data_at.is_some());
    run.step(DATA_FLOWING_MS);
    run.press();
    run.step(1);
    let state = run.tracker.state();
    assert_eq!(state.last_data_at, before.last_data_at);
    assert!(state.last_connected_at.is_some());
    assert_eq!(run.word(), Some("reconnecting"));
    assert!(run.pulsing());
}

/// With bars on the chart: no overlay, and the word carries the age and the
/// one-click Reconnect, with the chip up.
#[test]
fn offline_with_bars_goes_to_the_status_bar() {
    let mut run = Run::new();
    run.connected();
    run.trades = 5;
    run.step(10);
    run.transport = Transport::Reconnecting;
    run.verdict = FAILED;
    run.step(42_000);
    assert_eq!(run.overlay(), None);
    assert_eq!(
        run.tracker.status_word(run.now),
        Some(StatusWord {
            word: "offline",
            pulses: false,
            age: Some("00:42".to_owned()),
            reconnect: true,
        })
    );
    assert!(run.tracker.chip().is_some());
    assert!(run.tracker.has_recovery_door());
}

/// A press shows the attempt at once and for at least a second, however
/// fast the new session fails, and failing returns to the latch.
#[test]
fn a_press_is_shown_at_once_and_holds() {
    let mut run = Run::new();
    run.verdict = FAILED;
    run.step(OVERLAY_DELAY_MS);
    assert_eq!(run.link(), Link::Offline);
    run.press();
    run.verdict = Verdict::Failed {
        provider_says: Some("the bridge refused"),
    };
    run.step(1);
    let words = run.overlay().expect("up");
    assert_eq!(words.verb, "Reconnecting to", "even before any connection");
    assert!(!words.reconnect);
    assert_eq!(
        run.word(),
        Some("reconnecting"),
        "at once, not after a blip"
    );
    run.step(PRESS_HOLD_MS - 1);
    assert_eq!(run.link(), Link::Attempting);
    run.step(1);
    assert_eq!(run.link(), Link::Offline);
    assert!(run.overlay().expect("up").reconnect);
}

/// Vocabulary follows the capability: a source with no transport has no
/// data, never a connection problem, and offers no Reconnect.
#[test]
fn a_source_with_no_transport_has_no_data_rather_than_no_connection() {
    let mut run = Run::new();
    run.has_transport = false;
    run.step(OVERLAY_DELAY_MS);
    let words = run.overlay().expect("up");
    assert_eq!(words.verb, "No data for");
    assert_eq!(words.meta, "Binance · 0 trades");
    assert!(!words.reconnect);
    assert_eq!(run.word(), Some("no data"));
    assert_eq!(run.tracker.chip(), None);
    assert!(!run.tracker.has_recovery_door());
    // Still being read: not "no data".
    run.jobs.set_active(LoadingTask::ReplaySession, true);
    run.step(1);
    assert_eq!(run.overlay(), None);
    run.jobs.set_active(LoadingTask::ReplaySession, false);
    run.empty_pane = false;
    run.any_bars = true;
    run.step(1);
    assert_eq!(run.word(), Some("replay"));
}

/// The chip's mapping: book first, one row per capture status.
#[test]
fn the_book_maps_every_capture_status() {
    for (status, book, word) in [
        (CaptureStatus::Disabled, Book::Off, "book off"),
        (
            CaptureStatus::Connecting,
            Book::Connecting,
            "book connecting",
        ),
        (
            CaptureStatus::Buffering,
            Book::Connecting,
            "book connecting",
        ),
        (
            CaptureStatus::SnapshotFetching,
            Book::Connecting,
            "book connecting",
        ),
        (
            CaptureStatus::Resyncing { reason: "gap" },
            Book::Connecting,
            "book connecting",
        ),
        (
            CaptureStatus::Live {
                generation: 1,
                last_update_id: 1,
            },
            Book::Synced,
            "book synced",
        ),
        (
            CaptureStatus::Disconnected { error_class: "x" },
            Book::Lost,
            LOST,
        ),
        (CaptureStatus::Error, Book::Lost, LOST),
        (CaptureStatus::WorkerDown, Book::Lost, LOST),
    ] {
        assert_eq!(Book::of(&status), book);
        assert_eq!(book_dot(book).hover, word);
    }
}

#[test]
fn the_chip_comes_up_for_a_stream_that_is_not_well_and_off_alone_does_not_raise_it() {
    let mut run = Run::new();
    run.step(BLIP_MS);
    run.book = Book::Off;
    run.connected();
    assert_eq!(run.tracker.chip(), None, "book off alone raises nothing");
    run.book = Book::Connecting;
    run.step(0);
    run.step(BLIP_MS - 1);
    assert_eq!(run.tracker.chip(), None, "a book blip shows nothing");
    run.step(1);
    let dots = run.tracker.chip().expect("standing sync raises it");
    assert_eq!(dots[1].look, DotLook::Pulsing);
    assert_eq!(dots[0].look, DotLook::Solid, "only the book moves");
    assert_eq!(dots[2].look, DotLook::Solid);
    run.book = Book::Synced;
    run.step(1);
    assert_eq!(run.tracker.chip(), None, "well again at once");
    run.book = Book::Lost;
    run.step(0);
    run.step(BLIP_MS);
    let dots = run.tracker.chip().expect("up");
    assert_eq!(dots[1].hover, LOST);
    assert_eq!(dots[1].look, DotLook::Faint);
}

#[test]
fn offline_is_not_syncing_the_book() {
    let mut run = Run::new();
    run.jobs.set_active(LoadingTask::BookSync, true);
    run.step(0);
    run.step(SLOT_DELAY_MS);
    assert!(run.tracker.state().current_job.is_some());
    run.verdict = FAILED;
    run.step(SLOT_HOLD_MS);
    assert_eq!(run.tracker.state().current_job, None);
}

/// Nothing tries while the feed is offline, so the book does not pulse.
#[test]
fn the_book_does_not_pulse_on_a_feed_that_is_offline() {
    let mut run = Run::new();
    run.book = Book::Connecting;
    run.verdict = FAILED;
    run.step(BLIP_MS);
    run.step(BLIP_MS);
    assert_eq!(run.tracker.state().book, Book::Idle);
    assert_eq!(run.tracker.chip().expect("up")[1].hover, "book idle");
}

#[test]
fn the_slot_waits_a_second_holds_half_a_second_and_the_newest_job_wins() {
    let mut run = Run::new();
    let job = |run: &Run| run.tracker.state().current_job.map(|job| job.task);
    run.jobs.begin(LoadingTask::History);
    run.step(0);
    run.step(SLOT_DELAY_MS - 1);
    assert_eq!(job(&run), None, "under a second, nothing");
    run.step(1);
    assert_eq!(job(&run), Some(LoadingTask::History));

    // A newer job replaces it once the hold has run, never stacked.
    run.jobs.set_active(LoadingTask::BookSync, true);
    run.step(0);
    run.step(SLOT_DELAY_MS);
    assert_eq!(job(&run), Some(LoadingTask::BookSync));

    // The job ending at once still leaves the word up long enough to read.
    run.jobs.set_active(LoadingTask::BookSync, false);
    run.jobs.set_active(LoadingTask::History, false);
    run.step(SLOT_HOLD_MS - 1);
    assert_eq!(job(&run), Some(LoadingTask::BookSync));
    run.step(1);
    assert_eq!(job(&run), None);

    // A job that ends before its second never appeared at all.
    run.jobs.set_active(LoadingTask::BarRebuild, true);
    run.step(0);
    run.step(SLOT_DELAY_MS - 1);
    run.jobs.set_active(LoadingTask::BarRebuild, false);
    run.step(1);
    assert_eq!(job(&run), None);
}

#[test]
fn a_percent_is_only_ever_a_measured_one() {
    let job = |fraction| Job {
        task: LoadingTask::BarRebuild,
        fraction,
    };
    assert_eq!(job(None).text(), "rebuilding bars");
    assert_eq!(job(Some(0.62)).text(), "rebuilding bars 62%");
    assert_eq!(job(Some(1.7)).text(), "rebuilding bars 100%");
}

#[test]
fn another_symbol_starts_from_nothing() {
    let mut run = Run::new();
    run.transport = Transport::Connected;
    run.step(10);
    assert!(run.tracker.state().last_connected_at.is_some());
    let now = run.now + 1;
    run.tracker.observe(
        &ConnectionFacts {
            now_ms: now,
            symbol: "ETHUSDT",
            attached_ms: now,
            timeline_generation: 1,
            has_transport: true,
            transport: Transport::Connecting,
            verdict: Verdict::None,
            live_trades: 0,
            empty_pane: true,
            any_bars: false,
            flow_bars: false,
            book: Book::Off,
            fraction: None,
        },
        &run.jobs,
    );
    assert_eq!(run.tracker.state().last_connected_at, None);
    assert_eq!(
        run.tracker.status_word(now),
        None,
        "not a press: it settles"
    );
}

#[test]
fn a_running_job_outranks_the_remark_in_the_slot() {
    let mut run = Run::new();
    assert_eq!(run.tracker.slot(None), None);
    let note = Some("history reached its end");
    assert_eq!(
        run.tracker.slot(note),
        Some(("history reached its end".to_owned(), false))
    );
    run.jobs.begin(LoadingTask::History);
    run.step(0);
    run.step(SLOT_DELAY_MS);
    let (text, job) = run.tracker.slot(note).expect("the job speaks");
    assert!(job);
    assert!(text.starts_with("loading history."), "{text}");
    let mut seen = vec![text];
    for _ in 0..3 {
        run.step(ATTEMPT_DOT_MS);
        seen.push(run.tracker.slot(note).expect("still running").0);
    }
    assert_eq!(
        seen.iter().collect::<std::collections::BTreeSet<_>>().len(),
        3,
        "the dots walk: {seen:?}"
    );
}

#[test]
fn durations_read_as_said() {
    assert_eq!(spoken_ago(42_000), "42 s");
    assert_eq!(spoken_ago(180_000), "3 min");
    assert_eq!(spoken_ago(3 * 3_600_000), "3 h");
    assert_eq!(quantick_engine::civil::fmt_duration(42_000), "00:42");
    assert_eq!(quantick_engine::civil::fmt_duration(3_729_000), "1:02:09");
    assert_eq!(quantick_engine::civil::fmt_duration(-5), "00:00");
}
