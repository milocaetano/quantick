#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![allow(clippy::unreachable)]
use super::*;
use crate::contract_roll::AutoRoll;
use crate::market_tab::RecoveredFeed;
use crate::market_tab::{LentTab, MarketTab, MarketTabHost, SourceOutcome, SourceRefusal};
use crate::test_support::run_call;
use crate::test_support::{FAKE_DEFAULT_REACH, FakeAccess, FakeWindow, fake_config};
use quantick_control::registry::RevisionPolicy;
use quantick_control_host::{actions::ActionRegistry, journal::EventActor};
use quantick_session::{HistoryAct, HistoryOutcome, SessionSnapshot};
use quantick_sources::history_reach::HistoryReach;
use quantick_sources::recovery::Recovery;
use quantick_stores::config::AppConfig;
use serde_json::{Value, json};

/// The one tab: its pair, how many switches it took, and what its source
/// owner answers a switch with; it moves only on `Applied`.
struct Market {
    feed: String,
    symbol: String,
    replay: bool,
    switches: usize,
    answer: SourceOutcome,
    held: Option<String>,
}
impl MarketTab for Market {
    fn market(&self) -> FeedSelection {
        FeedSelection {
            feed_id: self.feed.clone(),
            symbol: self.symbol.clone(),
            replay: self.replay,
        }
    }
    fn switch_market(&mut self, _config: &AppConfig, feed_id: &str, symbol: &str) -> SourceOutcome {
        self.switches += 1;
        if self.answer.applied() {
            self.feed = feed_id.into();
            self.symbol = symbol.into();
        }
        self.answer
    }
    fn paper_open(&self) -> bool {
        false
    }
    fn leave_block(&self) -> Option<String> {
        self.held.clone()
    }
    fn unlisted(&self) -> Option<String> {
        None
    }
    fn roll_memory(&mut self) -> &mut AutoRoll {
        unreachable!("a source switch never reads the roll memory")
    }
    fn recover(&mut self, _config: &AppConfig, _recovery: Recovery) -> RecoveredFeed {
        unreachable!("a source switch never recovers the feed")
    }
    fn pages_history(&self, _config: &AppConfig) -> bool {
        false
    }
    fn history(&mut self, _config: &AppConfig, _act: HistoryAct) -> HistoryOutcome {
        unreachable!("a source switch never presses History")
    }
    fn load_older_candles(
        &mut self,
        _: &AppConfig,
        _: u64,
    ) -> (bool, quantick_sources::candles::OlderCandles) {
        unreachable!("a source switch never asks for candles")
    }
    fn session(&self) -> SessionSnapshot {
        unreachable!("a source switch never presses History")
    }
}

/// A window of one tab, id 7, over a spot and a futures feed.
struct Window {
    tab: Market,
    config: AppConfig,
    default: HistoryReach,
}
impl Window {
    fn on(feed: &str, symbol: &str) -> Self {
        Self {
            tab: Market {
                feed: feed.into(),
                symbol: symbol.into(),
                replay: false,
                switches: 0,
                answer: SourceOutcome::Applied,
                held: None,
            },
            config: fake_config(&[
                ("spot", &["BTCUSDT"], &[]),
                ("futures", &["BTCUSDT.p"], &[]),
            ]),
            default: FAKE_DEFAULT_REACH,
        }
    }
}
crate::test_support::fake_tab_directory!(Window, |_host| [7]);
impl crate::OpenTabs for Window {
    type Tab = Market;
    type Workspace = Self;
    fn workspace_reads(&self) -> &Self {
        self
    }
    fn tab_count(&self) -> usize {
        1
    }
    fn open_tab(&self, _index: usize) -> Option<&Market> {
        Some(&self.tab)
    }
    fn config(&self) -> &AppConfig {
        &self.config
    }
    fn rail_magnet(&self) -> bool {
        false
    }
}
impl MarketTabHost for Window {
    fn market_tab_mut(&mut self, _index: usize) -> Option<LentTab<'_>> {
        Some(LentTab {
            tab: &mut self.tab,
            config: &self.config,
            history_default: &mut self.default,
        })
    }
    fn drawing_gesture_on(&self, _feed_id: &str, _from: &str, _to: &str) -> bool {
        false
    }
    fn carry_market_drawings(&mut self, _feed_id: &str, _from: &str, _to: &str) -> usize {
        0
    }
}
fn call(window: &mut Window, input: Value) -> Result<Value, ControlError> {
    run_call::<FeedSourceInput, _>(
        window,
        &mut FakeAccess::with_budget(0),
        &FakeWindow::assistant(),
        &input,
    )
}
#[test]
fn source_selection_validates_before_mutation_and_retries_without_another_switch() {
    let mut window = Window::on("spot", "BTCUSDT");
    for invalid in [
        json!({"tab_id":"8","feed_id":"futures","symbol":"BTCUSDT.p"}),
        json!({"tab_id":"7","feed_id":"futures","symbol":"BTCUSDT"}),
        json!({"tab_id":"7","feed_id":"missing","symbol":"BTCUSDT.p"}),
        json!({"tab_id":"7","feed_id":"futures","symbol":"BTCUSDT.p","extra":true}),
    ] {
        assert!(call(&mut window, invalid).is_err());
        assert_eq!(window.tab.switches, 0);
        assert_eq!(window.tab.symbol, "BTCUSDT");
    }
    let input = json!({"tab_id":"7","feed_id":"futures","symbol":"BTCUSDT.p"});
    window.tab.replay = true;
    assert!(
        call(&mut window, input.clone())
            .unwrap_err()
            .message
            .contains("recorded session")
    );
    assert_eq!(window.tab.switches, 0);
    window.tab.replay = false;
    assert_eq!(call(&mut window, input.clone()).unwrap()["changed"], true);
    assert_eq!(call(&mut window, input).unwrap()["timeline_kept"], true);
    assert_eq!(window.tab.switches, 1);
    assert_eq!(window.tab.symbol, "BTCUSDT.p");
}

/// Both acts that throw a timeline away say so in the descriptor a client
/// reads before calling: irreversible, behind `cockpit.recover`, carrying
/// `timeline_rebuilt`, with a stale-input text that names the journal event.
/// Neither claims `destructive`: the registry couples it to a `Required`
/// revision this host's strict tier refuses to receive, so the claim would be
/// a guarantee nothing delivers. The reconnect beside them keeps the trader's
/// work and stays reversible.
#[test]
fn source_selection_and_reload_declare_their_rebuild_without_a_revision_promise() {
    let mut sources = ActionRegistry::<Window, FakeAccess>::new();
    register(&mut sources).expect("the source descriptor is valid");
    let mut recoveries = ActionRegistry::<FakeWindow, FakeAccess>::new();
    crate::recovery::register(&mut recoveries).expect("the recovery descriptors are valid");
    let descriptors: Vec<_> = sources
        .descriptors()
        .chain(recoveries.descriptors())
        .cloned()
        .collect();
    let named = |id: &str| {
        descriptors
            .iter()
            .find(|descriptor| descriptor.id.as_str() == id)
            .unwrap_or_else(|| panic!("{id} is registered"))
            .clone()
    };
    let source = named("feed.source.set");
    let reload = named("feed.reload");
    for descriptor in [&source, &reload] {
        let id = descriptor.id.as_str();
        assert!(!descriptor.destructive, "{id} promises no revision check");
        assert!(!descriptor.reversible, "{id} cannot be undone");
        assert_eq!(
            descriptor.revision_policy,
            RevisionPolicy::OptionalForAdditive,
            "{id}"
        );
        let safety = descriptor
            .stale_input_safety
            .as_deref()
            .unwrap_or_else(|| panic!("{id} states why a stale caller is bounded"));
        for event in ["feed.timeline.rebuilt", "feed.source.changed"] {
            assert!(safety.contains(event), "{id} names {event}");
        }
        assert!(
            descriptor
                .risk_flags
                .iter()
                .any(|flag| flag.as_str() == "timeline_rebuilt"),
            "{id} carries timeline_rebuilt"
        );
        let permissions: Vec<_> = descriptor
            .required_permissions
            .iter()
            .map(|permission| permission.as_str().to_owned())
            .collect();
        assert_eq!(permissions, ["cockpit", "cockpit.recover"], "{id}");
    }
    assert_eq!(source.effect, reload.effect);
    let reconnect = named("feed.reconnect");
    assert!(!reconnect.destructive, "a reconnect keeps the timeline");
    assert!(reconnect.reversible);
}

/// Who switched a tab's market, and from what to what, is on the record,
/// whoever it was: the trader's own call and an assistant's journal the same
/// event under their own names. Repeating the active pair switches nothing
/// and records nothing.
#[test]
fn a_changed_source_journals_who_switched_it_from_what_to_what() {
    for actor in [FakeWindow::trader(), FakeWindow::assistant()] {
        let mut window = Window::on("spot", "BTCUSDT");
        let mut access = FakeAccess::with_budget(0);
        let input = json!({"tab_id":"7","feed_id":"futures","symbol":"BTCUSDT.p"});
        let result = run_call::<FeedSourceInput, _>(&mut window, &mut access, &actor, &input)
            .expect("the switch answers");
        run_call::<FeedSourceInput, _>(&mut window, &mut access, &actor, &input)
            .expect("the repeat answers");
        assert_eq!(window.tab.switches, 1);
        assert_eq!(access.events.len(), 1, "one switch, one record");
        let event = &access.events[0];
        assert_eq!(event.module_id.as_str(), "feed");
        assert_eq!(event.kind.as_str(), "feed.source.changed");
        assert_eq!(event.actor, Some(EventActor::from(&actor)));
        let expected = json!({
            "tab_id": "7",
            "feed_id": "futures",
            "symbol": "BTCUSDT.p",
            "from_feed_id": "spot",
            "from_symbol": "BTCUSDT",
            "changed": true,
            "timeline_kept": false,
        });
        assert_eq!(event.payload, json!({ "feed_source": expected }));
        assert_eq!(result, expected, "the caller reads what the journal reads");
    }
}

/// `tab.market.set` is `feed.source.set` under the tab's market names: the
/// same checks, one switch, the same journal row, and a repeat moves nothing.
#[test]
fn tab_market_set_is_the_source_switch_under_market_names() {
    let mut window = Window::on("spot", "BTCUSDT");
    let mut access = FakeAccess::with_budget(0);
    let actor = FakeWindow::assistant();
    let set_market = crate::call::handler::<TabMarketSetInput, Window, FakeAccess>();
    let mut set =
        |window: &mut Window, input: Value| set_market(window, &mut access, &actor, &input);
    for invalid in [
        json!({"tab":"8","feed":"futures","symbol":"BTCUSDT.p"}),
        json!({"tab":"7","feed":"futures","symbol":"BTCUSDT"}),
        json!({"tab":"7","feed_id":"futures","symbol":"BTCUSDT.p"}),
    ] {
        assert!(set(&mut window, invalid).is_err());
    }
    assert_eq!(window.tab.switches, 0, "a refusal switches nothing");
    let input = json!({"tab":"7","feed":"futures","symbol":"BTCUSDT.p"});
    let switched = set(&mut window, input.clone()).expect("the switch answers");
    assert_eq!(
        switched,
        json!({
            "tab": "7",
            "feed": "futures",
            "symbol": "BTCUSDT.p",
            "from_feed": "spot",
            "from_symbol": "BTCUSDT",
            "changed": true,
        })
    );
    let repeat = set(&mut window, input).expect("the repeat answers");
    assert_eq!(repeat["changed"], false);
    assert_eq!(window.tab.switches, 1);
    assert_eq!(access.events.len(), 1, "one switch, one record");
    assert_eq!(access.events[0].kind.as_str(), "feed.source.changed");
    let mut registry = ActionRegistry::<Window, FakeAccess>::new();
    register(&mut registry).expect("both descriptors are valid");
    let ids: Vec<_> = registry
        .descriptors()
        .map(|d| d.id.as_str().to_owned())
        .collect();
    assert_eq!(ids, ["feed.source.set", "tab.market.set"]);
}

/// What the broker holds on the tab's asset refuses another symbol in its own
/// words, before the source owner is asked.
#[test]
fn a_switch_off_an_asset_the_broker_holds_is_refused_with_its_reason() {
    let mut window = Window::on("spot", "BTCUSDT");
    window.tab.held = Some("BTCUSDT is held".to_owned());
    let (mut access, actor) = (FakeAccess::with_budget(0), FakeWindow::assistant());
    let input = json!({"tab_id":"7","feed_id":"futures","symbol":"BTCUSDT.p"});
    let error = run_call::<FeedSourceInput, _>(&mut window, &mut access, &actor, &input)
        .expect_err("refused");
    assert_eq!(error.message, "BTCUSDT is held");
    assert_eq!((window.tab.switches, access.events.len()), (0, 0));
}

/// A switch the tab's source owner refuses or snaps back claims nothing, under
/// either name: the answer names the owner's reason, says `changed: false`,
/// shows the pair still on screen, and nothing is journaled.
#[test]
fn a_switch_the_source_owner_does_not_apply_says_why_and_claims_nothing() {
    let rows = [
        ("snapped back", SourceOutcome::SnappedBack, "snapped_back"),
        (
            "refused under a recording",
            SourceOutcome::Refused(SourceRefusal::RecordingOwnsSource),
            "recording_owns_source",
        ),
        (
            "refused as already streaming",
            SourceOutcome::Refused(SourceRefusal::Unchanged),
            "unchanged",
        ),
        (
            "refused without transport",
            SourceOutcome::Refused(SourceRefusal::NoTransport),
            "no_transport",
        ),
        (
            "refused on an unknown feed",
            SourceOutcome::Refused(SourceRefusal::UnknownFeed),
            "unknown_feed",
        ),
    ];
    for (row, answer, reason) in rows {
        let mut window = Window::on("spot", "BTCUSDT");
        window.tab.answer = answer;
        let mut access = FakeAccess::with_budget(0);
        let actor = FakeWindow::assistant();
        let input = json!({"tab_id":"7","feed_id":"futures","symbol":"BTCUSDT.p"});
        let result =
            run_call::<FeedSourceInput, _>(&mut window, &mut access, &actor, &input).expect(row);
        let expected = json!({
            "tab_id": "7",
            "feed_id": "spot",
            "symbol": "BTCUSDT",
            "from_feed_id": "spot",
            "from_symbol": "BTCUSDT",
            "changed": false,
            "timeline_kept": true,
            "refusal": reason,
        });
        assert_eq!(result, expected, "{row}");
        let set_market = crate::call::handler::<TabMarketSetInput, Window, FakeAccess>();
        let input = json!({"tab":"7","feed":"futures","symbol":"BTCUSDT.p"});
        let set = set_market(&mut window, &mut access, &actor, &input).expect(row);
        assert_eq!(set["changed"], false, "{row}");
        assert_eq!(set["refusal"], reason, "{row}");
        assert_eq!(
            window.tab.switches, 2,
            "{row}: the owner was asked each time"
        );
        assert!(access.events.is_empty(), "{row}: nothing is journaled");
    }
}

/// Each refusal reads as its own reason in the trader's words, the one the
/// palette's toast puts after the market it could not reach.
#[test]
fn each_switch_refusal_names_its_own_reason() {
    let rows = [
        (
            SourceSwitchRefusal::Unchanged,
            "the tab already streams that market",
        ),
        (
            SourceSwitchRefusal::RecordingOwnsSource,
            "a recording plays in the tab; close it to go live",
        ),
        (
            SourceSwitchRefusal::NoTransport,
            "the tab's source has no transport to switch",
        ),
        (
            SourceSwitchRefusal::UnknownFeed,
            "the tab's feed is not in the config",
        ),
        (
            SourceSwitchRefusal::SnappedBack,
            "the tab's selection went back to the market it streams",
        ),
    ];
    for (refusal, reason) in rows {
        assert_eq!(refusal.reason(), reason, "{refusal:?}");
    }
    assert_eq!(
        crate::contract_roll::refused_switch_toast("WINZ26", SourceSwitchRefusal::NoTransport),
        "Could not switch to WINZ26: the tab's source has no transport to switch"
    );
}

#[test]
fn the_notice_names_the_roll_on_offer_or_its_refusal_and_stays_v1() {
    let attention = || FeedNoticeSnapshot::from_summary(("attention", true, true));
    let bare = serde_json::to_value(attention()).unwrap();
    assert_eq!(
        bare,
        serde_json::json!({
            "kind": "attention",
            "headline_present": true,
            "next_step_present": true,
            "text_availability": "redacted_pending_attention_scope",
        }),
        "a notice with no roll serializes exactly as v1 did"
    );
    let offered = attention().with_unlisted(Some("WINV26"), Some(Ok("WINZ26")));
    assert_eq!(offered.roll_to.as_deref(), Some("WINZ26"));
    assert_eq!(offered.roll_refused, None);
    let refused = attention().with_unlisted(Some("WINV26"), Some(Err("Finish it first")));
    assert_eq!(refused.roll_to, None);
    assert_eq!(refused.roll_refused.as_deref(), Some("Finish it first"));
    let read: FeedNoticeSnapshot = serde_json::from_value(bare).unwrap();
    assert_eq!(read, attention(), "a v1 payload reads with no roll");
}

/// The flags of the retired Spot vs Perp, OI + Funding and Liquidations
/// panes.
#[test]
fn a_snapshot_naming_a_retired_derivative_flag_still_reads() {
    let caps = FeedCapabilitiesSnapshot::from(quantick_stores::config::FeedCapabilities::none());
    for retired in ["spot_perp_pair", "open_interest", "funding", "liquidations"] {
        let mut old = serde_json::to_value(&caps).unwrap();
        old[retired] = serde_json::Value::Bool(true);
        let read: FeedCapabilitiesSnapshot = serde_json::from_value(old).unwrap();
        assert_eq!(
            read, caps,
            "{retired}: the retired field is ignored, not refused"
        );
    }
}

/// One row per side origin: only a side the venue stamps is declared, and a
/// recording is declared only when its header names no inference.
#[test]
fn only_a_venue_reported_side_is_declared() {
    let recorded = |label: Option<&str>| SideOrigin::Recording(label.map(str::to_owned));
    let inferred = "inferred_or_derived";
    let rows = [
        (
            "venue",
            true,
            SideOrigin::VenueReported,
            "venue_reported",
            false,
        ),
        (
            "quote-derived prints",
            false,
            SideOrigin::VenueReported,
            inferred,
            false,
        ),
        (
            "mt5 broker flags",
            true,
            SideOrigin::BrokerFlags,
            inferred,
            false,
        ),
        ("tick rule", true, SideOrigin::TickRule, inferred, false),
        (
            "recorded tick rule",
            true,
            recorded(Some("tick_rule")),
            inferred,
            true,
        ),
        (
            "recorded bid/ask",
            true,
            recorded(Some("bid_ask")),
            inferred,
            true,
        ),
        (
            "recorded broker flags",
            true,
            recorded(Some("flags")),
            inferred,
            true,
        ),
        (
            "recording naming no source",
            true,
            recorded(None),
            inferred,
            true,
        ),
        (
            "recorded venue side",
            true,
            recorded(Some("venue")),
            "recording_declared",
            true,
        ),
    ];
    for (row, traded_volume, origin, side, replay) in rows {
        let provenance = market_data_provenance(traded_volume, &origin);
        assert_eq!(provenance.aggressor_side, side, "{row}");
        assert_eq!(provenance.replay, replay, "{row}");
    }
}

/// A live MT5 feed's origin is the configured side source; every other venue
/// stamps its own sides; a playing recording speaks for itself.
#[test]
fn the_side_origin_follows_the_feed_config_and_the_recording() {
    let mt5 = |side_source: &str| -> AppConfig {
        serde_json::from_value(json!({
            "default_feed": "mt", "default_symbol": "WIN$N",
            "feeds": [{ "id": "mt", "name": "mt", "provider": "metatrader", "symbols": ["WIN$N"] }],
            "metatrader": { "side_source": side_source },
        }))
        .expect("a valid config")
    };
    let binance = fake_config(&[("fake", &["FAKE"], &[])]);
    let header = quantick_replay::format::parse_header(
        "# side_source=bid_ask\nDate,Time,Price,Volume,Side\n",
    )
    .expect("a valid header");
    let rows = [
        (
            "mt5 flags",
            mt5("flags"),
            "mt",
            None,
            SideOrigin::BrokerFlags,
        ),
        (
            "mt5 tick rule",
            mt5("tick_rule"),
            "mt",
            None,
            SideOrigin::TickRule,
        ),
        (
            "binance",
            binance.clone(),
            "fake",
            None,
            SideOrigin::VenueReported,
        ),
        (
            "unknown feed",
            binance.clone(),
            "gone",
            None,
            SideOrigin::VenueReported,
        ),
        (
            "recording",
            binance,
            "fake",
            Some(&header),
            SideOrigin::Recording(Some("bid_ask".to_owned())),
        ),
    ];
    for (row, config, feed, recording, expected) in rows {
        assert_eq!(SideOrigin::of(&config, feed, recording), expected, "{row}");
    }
}

#[test]
fn a_tape_gap_reads_as_its_market_time_bounds_and_length() {
    let gap = quantick_sources::feed_event::FeedGap {
        from_ms: 1_000,
        to_ms: 4_500,
    };
    let snapshot = FeedGapSnapshot::from(&gap);
    assert_eq!(snapshot.from_unix_ms, 1_000);
    assert_eq!(snapshot.to_unix_ms, 4_500);
    assert_eq!(snapshot.duration_ms, 3_500);
}

#[test]
fn a_stall_names_its_first_recovery_and_publishes_none_of_its_words() {
    let stall = FeedStallSnapshot::new(Recovery::Reload, true);
    assert_eq!(stall.primary_recovery, Recovery::Reload.wire_name());
    assert!(stall.needs_attention);
    assert_eq!(stall.text_availability, "redacted_pending_attention_scope");
}

/// Each switch call is docked under the name it is asked by, and the
/// trader's hand gets the agent's answer and journals the agent's row.
#[test]
fn each_switch_call_runs_alike_for_the_hand_and_an_agent() {
    use quantick_control_wire::command::Invoke;
    let mut actions = ActionRegistry::<Window, FakeAccess>::new();
    register(&mut actions).unwrap();
    let set = TabMarketSetInput {
        tab: WireU64::new(7),
        feed: "futures".to_owned(),
        symbol: "BTCUSDT.p".to_owned(),
    };
    let set = Invoke::new(TAB_MARKET_SET_COMMAND, &set);
    let source = json!({"tab_id": "7", "feed_id": "futures", "symbol": "BTCUSDT.p"});
    let rows = [
        (set.id, set.version, set.input, "tab.market.set"),
        (FEED_SOURCE_CAPABILITY_ID, 1, source, "feed.source.set"),
    ];
    for (id, version, input, named) in rows {
        let action = actions.lookup(id, version).unwrap();
        assert_eq!(action.descriptor.id.as_str(), named);
        let [agent, hand] = [FakeWindow::assistant(), FakeWindow::trader()].map(|actor| {
            let mut window = Window::on("spot", "BTCUSDT");
            let mut access = FakeAccess::with_budget(0);
            let answer = (action.handler)(&mut window, &mut access, &actor, &input).unwrap();
            let [event] = &access.events[..] else {
                unreachable!("{named} journals one row")
            };
            let who = event.actor.clone();
            assert_eq!(who, Some(EventActor::from(&actor)), "{named}");
            let row = (event.module_id.clone(), event.kind.clone());
            (answer, row, event.payload.clone())
        });
        assert_eq!(agent, hand, "{named}");
        assert_eq!(agent.0["changed"], true, "{named}");
    }
}
