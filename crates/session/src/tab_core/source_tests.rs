//! The source commands walked against a recording tab: a real core, seams
//! and roll, every window effect written down in the order it was asked for.

use quantick_drawings::DrawingId;
use quantick_engine::DealSample;
use quantick_sources::config::ProviderKind;
use quantick_sources::recovery::AutoRoll;
use quantick_sources::seams::TimelineSeams;

use super::*;
use crate::tab_core_tests::config;

/// One effect the command asked of the window.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Call {
    /// A live spawn: its provider, whether it kept the timeline, and the
    /// resume floor standing when it ran.
    SpawnLive(ProviderKind, bool, Option<i64>),
    SpawnRecording,
    Detach,
    Flatten,
    CandlesChanged,
    ResetPanes,
    MarkDrawings,
    AwaitFill,
    Reset(bool),
    Stash,
    /// How many readings came back.
    Restore(usize),
    Bubbles,
    DisableBook,
    EnsureBook,
    ResumeSeam,
}

/// A tab on `alpha`/`AAA` whose window effects are recorded.
struct Owners {
    core: TabCore<DrawingId>,
    seams: TimelineSeams,
    auto_roll: AutoRoll,
    calls: Vec<Call>,
}

impl Owners {
    fn new() -> Self {
        Self {
            core: TabCore::new(
                "alpha".to_owned(),
                "AAA".to_owned(),
                crate::tab_core::test_now(),
            ),
            seams: TimelineSeams::default(),
            auto_roll: AutoRoll::default(),
            calls: Vec::new(),
        }
    }

    fn run(&mut self, command: SourceCommand<&'static str>, facts: SourceFacts) -> SourceOutcome {
        execute(command, &config(), facts, self)
    }
}

impl SourceOwners for Owners {
    type Drawing = DrawingId;
    /// The symbol the recording plays.
    type Recording = &'static str;
    fn parts(&mut self) -> SourceParts<'_, DrawingId> {
        SourceParts {
            core: &mut self.core,
            seams: &mut self.seams,
            auto_roll: &mut self.auto_roll,
        }
    }
    fn describe(&self, recording: &&'static str) -> RecordingNote {
        RecordingNote {
            label: (*recording).to_owned(),
            file: format!("{recording}.csv"),
            trades: 1,
            speed: 1.0,
        }
    }
    fn spawn_live(&mut self, provider: ProviderKind, keep_timeline: bool) {
        let floor = self.seams.floor();
        self.calls
            .push(Call::SpawnLive(provider, keep_timeline, floor));
    }
    fn spawn_recording(&mut self, recording: &'static str) -> Option<String> {
        self.calls.push(Call::SpawnRecording);
        Some(recording.to_owned())
    }
    fn detach_recording(&mut self) {
        self.calls.push(Call::Detach);
    }
    fn flatten_paper(&mut self) {
        self.calls.push(Call::Flatten);
    }
    fn candles_market_changed(&mut self) {
        self.calls.push(Call::CandlesChanged);
    }
    fn reset_panes(&mut self) {
        self.calls.push(Call::ResetPanes);
    }
    fn mark_drawings_market_changed(&mut self) {
        self.calls.push(Call::MarkDrawings);
    }
    fn await_opening_fill(&mut self) {
        self.calls.push(Call::AwaitFill);
    }
    fn reset_market_state(&mut self, keep_readings: bool) {
        self.calls.push(Call::Reset(keep_readings));
    }
    fn stash_readings(&mut self) {
        self.calls.push(Call::Stash);
    }
    fn restore_readings(&mut self, readings: &[DealSample]) {
        self.calls.push(Call::Restore(readings.len()));
    }
    fn apply_asset_bubbles(&mut self) {
        self.calls.push(Call::Bubbles);
    }
    fn disable_book(&mut self) {
        self.calls.push(Call::DisableBook);
    }
    fn ensure_book_capture(&mut self) {
        self.calls.push(Call::EnsureBook);
    }
    fn send_resume_seam(&mut self) {
        self.calls.push(Call::ResumeSeam);
    }
}

/// A live feed with a transport, charted up to `5_000`.
const LIVE: SourceFacts = SourceFacts {
    recording_attached: false,
    transport: true,
    latest_trade_ms: Some(5_000),
    broker_holds: false,
};

/// A recording plays: no transport behind it.
const RECORDING: SourceFacts = SourceFacts {
    recording_attached: true,
    transport: false,
    latest_trade_ms: Some(5_000),
    broker_holds: false,
};

/// What the broker holds keeps the tab on its asset, not on its feed: the
/// selection goes back to it, and the same asset may come from another feed.
#[test]
fn the_broker_holds_the_asset_and_not_the_feed() {
    let held = SourceFacts {
        broker_holds: true,
        ..LIVE
    };
    let refused = SourceOutcome::Refused(SourceRefusal::BrokerHolds);
    for (symbol, outcome) in [("CCC", refused), ("AAA", SourceOutcome::Applied)] {
        let mut owners = Owners::new();
        owners.core.select("beta", symbol);
        assert_eq!(owners.run(SourceCommand::Switch, held), outcome, "{symbol}");
        assert_eq!(owners.calls.is_empty(), !outcome.applied(), "{symbol}");
        assert_eq!(owners.core.symbol, "AAA");
        assert_eq!(owners.core.active.0 == "beta", outcome.applied());
    }
}

#[test]
fn every_refusal_spawns_nothing_and_resets_nothing() {
    type Setup = fn(&mut Owners);
    let diverged: Setup = |owners| owners.core.select("beta", "CCC");
    let unknown: Setup = |owners| owners.core.feed_id = "gone".to_owned();
    let none: Setup = |_| {};
    let held = SourceFacts {
        broker_holds: true,
        ..LIVE
    };
    let no_transport = SourceFacts {
        transport: false,
        ..LIVE
    };
    let rows: [(&str, SourceCommand<&str>, SourceFacts, Setup, SourceRefusal); 9] = [
        (
            "play a recording over what the broker holds",
            SourceCommand::OpenRecording("AAA"),
            held,
            none,
            SourceRefusal::BrokerHolds,
        ),
        (
            "switch to what streams",
            SourceCommand::Switch,
            LIVE,
            none,
            SourceRefusal::Unchanged,
        ),
        (
            "switch under a recording",
            SourceCommand::Switch,
            RECORDING,
            diverged,
            SourceRefusal::RecordingOwnsSource,
        ),
        (
            "reconnect a recording that claims a transport",
            SourceCommand::Reconnect,
            SourceFacts {
                transport: true,
                ..RECORDING
            },
            none,
            SourceRefusal::RecordingOwnsSource,
        ),
        (
            "reload a recording",
            SourceCommand::Reload,
            RECORDING,
            none,
            SourceRefusal::RecordingOwnsSource,
        ),
        (
            "reconnect without transport",
            SourceCommand::Reconnect,
            no_transport,
            none,
            SourceRefusal::NoTransport,
        ),
        (
            "reconnect an unknown feed",
            SourceCommand::Reconnect,
            LIVE,
            unknown,
            SourceRefusal::UnknownFeed,
        ),
        (
            "reload an unknown feed",
            SourceCommand::Reload,
            LIVE,
            unknown,
            SourceRefusal::UnknownFeed,
        ),
        (
            "close with nothing playing",
            SourceCommand::CloseRecording,
            LIVE,
            none,
            SourceRefusal::Unchanged,
        ),
    ];
    for (row, command, facts, setup, refusal) in rows {
        let mut owners = Owners::new();
        owners.seams.arm(Some(1_000));
        setup(&mut owners);
        let selected = (owners.core.feed_id.clone(), owners.core.symbol.clone());
        assert_eq!(
            owners.run(command, facts),
            SourceOutcome::Refused(refusal),
            "{row}"
        );
        assert!(owners.calls.is_empty(), "{row}: no effect asked");
        assert_eq!(owners.seams.floor(), Some(1_000), "{row}: the floor stands");
        let after = (owners.core.feed_id.clone(), owners.core.symbol.clone());
        assert_eq!(after, selected, "{row}: the selection stands");
        assert_eq!(
            owners.core.active,
            ("alpha".to_owned(), "AAA".to_owned()),
            "{row}"
        );
    }
}

#[test]
fn a_switch_to_an_unknown_feed_snaps_back_and_spawns_nothing() {
    let mut owners = Owners::new();
    owners.core.select("gone", "ZZZ");
    let outcome = owners.run(SourceCommand::Switch, LIVE);
    assert_eq!(outcome, SourceOutcome::SnappedBack);
    assert!(outcome.selection_changed() && !outcome.applied());
    assert_eq!(
        (owners.core.feed_id.as_str(), owners.core.symbol.as_str()),
        ("alpha", "AAA")
    );
    assert!(owners.calls.is_empty());
}

#[test]
fn a_switch_spawns_the_selection_then_resets_and_flattens_after_the_attach() {
    let mut owners = Owners::new();
    owners.core.select("beta", "CCC");
    assert_eq!(
        owners.run(SourceCommand::Switch, LIVE),
        SourceOutcome::Applied
    );
    assert_eq!(
        owners.calls,
        [
            Call::SpawnLive(ProviderKind::Hyperliquid, false, None),
            Call::CandlesChanged,
            Call::ResetPanes,
            Call::MarkDrawings,
            Call::AwaitFill,
            Call::Flatten,
            Call::EnsureBook,
            Call::Bubbles,
        ]
    );
    assert_eq!(owners.core.active, ("beta".to_owned(), "CCC".to_owned()));
    assert_eq!(owners.core.chip_label(), "CCC · Beta");
}

#[test]
fn a_reconnect_arms_the_floor_before_the_spawn_keeps_the_timeline_and_the_paper() {
    let mut owners = Owners::new();
    assert_eq!(
        owners.run(SourceCommand::Reconnect, LIVE),
        SourceOutcome::Applied
    );
    assert_eq!(
        owners.calls,
        [
            Call::SpawnLive(ProviderKind::Binance, true, Some(5_000)),
            Call::ResumeSeam,
            Call::EnsureBook,
        ],
        "no flatten and no reset"
    );
}

#[test]
fn a_reload_clears_the_floor_before_the_spawn_and_resets_the_timeline() {
    let mut owners = Owners::new();
    owners.seams.arm(Some(1_000));
    assert_eq!(
        owners.run(SourceCommand::Reload, LIVE),
        SourceOutcome::Applied
    );
    assert_eq!(
        owners.calls,
        [
            Call::SpawnLive(ProviderKind::Binance, false, None),
            Call::Reset(true),
            Call::EnsureBook,
        ],
        "the reset is what flattens and disarms"
    );
}

#[test]
fn opening_a_recording_flattens_before_the_spawn_and_takes_its_symbol() {
    let mut owners = Owners::new();
    let outcome = owners.run(SourceCommand::OpenRecording("WINJ26"), LIVE);
    assert_eq!(outcome, SourceOutcome::Applied);
    assert_eq!(
        owners.calls,
        [
            Call::CandlesChanged,
            Call::Flatten,
            Call::SpawnRecording,
            Call::Bubbles,
            Call::DisableBook,
            Call::Stash,
            Call::Reset(false),
        ]
    );
    assert_eq!(owners.core.symbol, "WINJ26");
    assert_eq!(
        owners.core.feed_id, "alpha",
        "the live feed id stays selected"
    );
    assert_eq!(owners.core.active, ("alpha".to_owned(), "AAA".to_owned()));
    assert_eq!(owners.core.chip_label(), "WINJ26 · Alpha");
}

#[test]
fn closing_a_recording_flattens_before_the_spawn_and_restores_the_readings_after_the_reset() {
    let mut owners = Owners::new();
    owners.run(SourceCommand::OpenRecording("WINJ26"), LIVE);
    let reading = DealSample {
        time_ms: 1,
        session_deals: 7,
    };
    owners.core.deal_recorder.stash(vec![reading; 2]);
    owners.calls.clear();
    assert_eq!(
        owners.run(SourceCommand::CloseRecording, RECORDING),
        SourceOutcome::Applied
    );
    assert_eq!(
        owners.calls,
        [
            Call::Detach,
            Call::CandlesChanged,
            Call::Bubbles,
            Call::Flatten,
            Call::SpawnLive(ProviderKind::Binance, false, None),
            Call::Reset(false),
            Call::Restore(2),
        ]
    );
    assert_eq!(
        (owners.core.feed_id.as_str(), owners.core.symbol.as_str()),
        ("alpha", "AAA")
    );
    assert!(
        owners.core.deal_recorder.take_stash().is_empty(),
        "the stash is spent"
    );
}

#[test]
fn closing_a_recording_whose_feed_left_the_config_resets_without_spawning() {
    let mut owners = Owners::new();
    owners.run(SourceCommand::OpenRecording("WINJ26"), LIVE);
    owners.core.active.0 = "gone".to_owned();
    owners.calls.clear();
    assert_eq!(
        owners.run(SourceCommand::CloseRecording, RECORDING),
        SourceOutcome::Applied
    );
    assert_eq!(
        owners.calls,
        [
            Call::Detach,
            Call::CandlesChanged,
            Call::Bubbles,
            Call::Reset(false)
        ]
    );
}
