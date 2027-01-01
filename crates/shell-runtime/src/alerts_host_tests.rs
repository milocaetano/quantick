#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The alert host over a session tab on the test shell: a live close reaches
//! the observer cache, a feed that is not connected suspends its alerts, a dense tape
//! that fires nothing allocates nothing.

use quantick_alerts::{
    AlertCommand, AlertId, AlertSpec, AlertStatus, Expiration, Frequency, Notification, Operator,
    Predicate, TargetRef, Unavailable,
};
use quantick_engine::bar_registry::definitions::TICK;
use quantick_session::HistoryPolicy;
use quantick_session::pane_alerts::Observer as _;
use quantick_session::tab::Tab;
use quantick_session::tab::alerts::{facts, observe_alert_lifecycle};
use quantick_session::tab::test_support::{FakePort, TestTab, test_config, trade};
use quantick_session::tab_core::Now;
use quantick_sources::feed_event::{FeedConnectionState, FeedEvent};
use quantick_stores::alerts::Observation;
use rust_decimal::Decimal;

use quantick_alerts::delivery::AlertState;
use quantick_engine::Side;
use quantick_session::script_strategies::{ArmSpec, ScriptArm};
use quantick_stores::alerts::Notice;
use quantick_workspace::arrangement::{Arrangement, TabId};
use quantick_workspace::lifetime::WorkspaceId;

use super::{Runtime, context};
use crate::audio::RecordingAlerts;
use crate::metrics::wall_clock_ms;
use crate::scripts::script_runtime;

quantick_test_support::scratch!();

/// A connected `binance`/`TESTUSDT` tab on one-trade bars, the alert store
/// beside it, and the scratch folder both live under.
struct Desk {
    _dir: ScratchDir,
    tab: TestTab,
    alerts: Runtime,
}

impl Desk {
    /// Backfilled with one print, so the first live print closes a bar.
    fn new() -> Self {
        let dir = ScratchDir::new("alerts-host");
        let now = Now {
            at: std::time::Instant::now(),
            wall_ms: 0,
        };
        let (feed, symbol) = ("binance".into(), "TESTUSDT".into());
        let port = FakePort::default();
        let mut tab: TestTab = Tab::new(0, feed, symbol, TICK.of(50), port, dir.join("tab"), now);
        tab.link.feed_connection = FeedConnectionState::Connected;
        tab.flow_pane.spec.retain(TICK.of(1));
        tab.apply_spec_changes();
        tab.apply_spec_changes();
        let alerts = Runtime::new(dir.join("alerts.toml"), 0);
        let mut desk = Self {
            _dir: dir,
            tab,
            alerts,
        };
        desk.feed(FeedEvent::Backfilled(vec![trade(1)]));
        desk
    }

    /// One frame's observed drain of `event`, as the window drains a tab.
    fn feed(&mut self, event: FeedEvent) {
        self.tab.port.events.push_back(event);
        self.frame();
    }

    fn frame(&mut self) {
        let policy = HistoryPolicy {
            progressive: true,
            venue_lead_in: false,
            frame: Default::default(),
        };
        self.alerts.begin_frame();
        self.tab.core.now.wall_ms = wall_clock_ms();
        let alerts = &mut self.alerts;
        (self.tab).drain_frame_observed(0, &test_config(), policy, alerts);
        self.alerts.end_frame();
    }

    /// An armed `close > 100` rule on the tab's flow chart, as written there.
    fn arm(&mut self, frequency: Frequency, level: f64) {
        let market = context(&self.tab, &self.tab.flow_pane, 0, 0).market;
        let spec = AlertSpec {
            version: quantick_alerts::FORMAT_VERSION,
            id: AlertId(0),
            name: "Close alert".into(),
            market,
            conditions: vec![Predicate {
                operator: Operator::GreaterThan,
                target: TargetRef::Value(level),
            }],
            frequency,
            expiration: Expiration::Never,
            message: "Price crossed".into(),
            notification: Notification {
                popup: true,
                toast: true,
                sound: Some("beep".into()),
                sound_seconds: None,
            },
        };
        let created = (self.alerts.core).command(AlertCommand::Create(spec), wall_clock_ms());
        created.expect("the alert is valid");
    }
}

/// A live print that closes a bar through an armed level reaches the alert
/// cache in `stores`, and the runtime records the trigger.
#[test]
fn live_close_reaches_the_alert_cache() {
    let mut desk = Desk::new();
    desk.arm(Frequency::PerBarClose, 100.0);
    let mut print = trade(2);
    print.price = Decimal::from(102);
    desk.feed(FeedEvent::Live(print));
    let history = desk.alerts.core.book.history(0, 10).unwrap();
    assert_eq!(history.len(), 1, "the closing print fires once");
}

/// The feed link's connection state reaches the observer as a source fact
/// (`quantick_alerts` owns suspension, reset and hydration silence).
#[test]
fn a_reconnecting_or_ended_feed_suspends_its_alerts() {
    for (name, state, closed) in [
        ("reconnecting", FeedConnectionState::Reconnecting, false),
        ("ended", FeedConnectionState::Connected, true),
    ] {
        let mut desk = Desk::new();
        desk.arm(Frequency::PerBarClose, 100.0);
        desk.tab.link.feed_connection = state;
        desk.tab.port.events_closed = closed;
        desk.frame();
        assert_eq!(
            status(&desk.alerts),
            AlertStatus::Suspended(Unavailable::SourceInactive),
            "{name}"
        );
    }
}

/// A dense tape that never reaches the armed level is answered from the
/// cache: a hundred thousand observations allocate nothing and fire nothing.
#[test]
fn a_dense_tape_that_fires_nothing_allocates_nothing() {
    use quantick_engine::work_meter;
    let mut desk = Desk::new();
    desk.arm(Frequency::PerBar, 10_000.0);
    let (tab, runtime) = (&desk.tab, &mut desk.alerts);
    observe_alert_lifecycle(tab, runtime);
    let print = trade(1);
    let observation = || {
        Some(Observation {
            trade: &print,
            received_at_ms: 2000,
            close: None,
        })
    };
    runtime.pane(facts(&tab.flow_pane), observation());
    assert_eq!(status(runtime), AlertStatus::Monitoring);
    let before = work_meter::tally();
    let started = std::time::Instant::now();
    for _ in 0..100_000 {
        runtime.pane(facts(&tab.flow_pane), observation());
    }
    let elapsed = started.elapsed();
    let spent = work_meter::tally().since(before);
    assert_eq!(
        spent.allocs, 0,
        "cached no-fire observations allocate nothing"
    );
    assert!(runtime.core.events.is_empty());
    // The base observer is the unit implementation.
    let mut baseline = ();
    let base_started = std::time::Instant::now();
    for _ in 0..100_000 {
        std::hint::black_box(&mut baseline).pane(facts(&tab.flow_pane), observation());
    }
    eprintln!(
        "alerts_dense_tape observations=100000 adapter_us={} base_us={} allocations={} bytes={}",
        elapsed.as_micros(),
        base_started.elapsed().as_micros(),
        spent.allocs,
        spent.alloc_bytes
    );
}

/// An armed JavaScript alarm's ring: the frame records it in the script history, answers it for the journal,
/// toasts it with the tab's market and sounds once.
#[test]
fn an_armed_script_ring_reaches_the_history_the_journal_and_a_toast() {
    let mut desk = Desk::new();
    let request = ScriptArm {
        pane_id: desk.tab.flow_pane.id,
        script: "every_bar.js",
        source: "indicator('Every bar');\nalert('close ' + close[0], { side: 'buy' });",
        runtime: Some(script_runtime()),
        spec: ArmSpec::alarm(Side::Buy),
    };
    let strategies = &mut desk.tab.core.market.strategies;
    (strategies.arm_script(request, Vec::new)).expect("the alarm arms");
    desk.feed(FeedEvent::Live(trade(2)));
    let Desk {
        _dir,
        tab,
        mut alerts,
    } = desk;
    let mut tabs = Arrangement::new(WorkspaceId(1), TabId(0), tab);
    let sink = RecordingAlerts::default();
    let mut audio = AlertState {
        alerts: Box::new(sink.clone()),
        alert_failure: None,
    };
    let delivered = alerts.deliver(&mut tabs, &mut audio);
    let alarms: Vec<_> = (delivered.scripts.iter())
        .map(|entry| (entry.sequence, entry.raised.alarm.indicator.as_str()))
        .collect();
    assert_eq!(alarms, [(1, "every_bar.js")], "journaled once");
    assert_eq!(
        alerts.core.script_alarms.last_sequence(),
        1,
        "in the history"
    );
    let [Notice::Toast(toast)] = delivered.notices.as_slice() else {
        panic!("one toast: {:?}", delivered.notices);
    };
    assert!(
        toast.starts_with("TESTUSDT ") && toast.contains("every_bar.js: close 100."),
        "{toast}"
    );
    assert_eq!(sink.cues().len(), 1, "one sound");
}

/// A close the trading lock could not make reaches the window as the popup
/// that is held, once, with no print and no paint in between.
#[test]
fn a_lock_close_that_did_not_go_through_is_delivered_once_as_a_held_popup() {
    use quantick_paper::fake_broker::{TradeMode, broker};
    use quantick_paper::trading_lock::{ClockTime, LockHandle, LockRules, TradingLock};
    use quantick_trading::{OrderIntent, RejectReason, VenueEvent, VenueRequest, VenueText};
    let mut desk = Desk::new();
    let mut rules = LockRules::default();
    rules.daily_loss.enabled = true;
    let lock = LockHandle::new(TradingLock::new(rules, None));
    let date = quantick_engine::civil::CivilDate::from_ymd(2026, 12, 3);
    lock.tell(0, date, ClockTime::hm(9, 0));
    let (venue, script) = broker(TradeMode::Demo);
    let account: &mut quantick_paper::PaperAccount = desk.tab.paper.account_mut();
    account.attach_broker(venue);
    script.borrow_mut().loses_flattens = true;
    account.seed(&trade(1));
    let buy = OrderIntent::market(Side::Buy, Decimal::from(100));
    assert!(account.try_place_intent(buy).is_ok());
    account.on_trade(&trade(2));
    account.set_trading_lock(lock);
    let mut fallen = trade(3);
    fallen.price = Decimal::ONE;
    account.on_trade(&fallen);
    assert_eq!(script.borrow().flattens, 1, "9900 points down: closed");
    let refused = VenueEvent::Rejected(RejectReason::Venue {
        code: Some(10_018),
        message: VenueText::new("Market closed"),
        request: Some(VenueRequest::Close),
    });
    script.borrow_mut().said.push(refused);
    for now_ms in [0, 100] {
        let _ = account.poll_broker(now_ms);
    }

    let Desk {
        _dir,
        tab,
        mut alerts,
    } = desk;
    let mut tabs = Arrangement::new(WorkspaceId(1), TabId(0), tab);
    let mut audio = AlertState {
        alerts: Box::new(RecordingAlerts::default()),
        alert_failure: None,
    };
    let held = alerts.deliver(&mut tabs, &mut audio).notices;
    let [Notice::Held(popup)] = held.as_slice() else {
        panic!("one held popup: {held:?}");
    };
    assert!(popup.title.ends_with("TESTUSDT is still open"), "{popup:?}");
    assert!(popup.message.contains("Market closed"), "{popup:?}");
    let raised = quantick_stores::alerts::HeldKind::LockClose { update: false };
    assert_eq!(popup.kind, raised, "not an update");
    assert!(alerts.deliver(&mut tabs, &mut audio).notices.is_empty());
}

/// The one armed alert's status.
fn status(runtime: &Runtime) -> AlertStatus {
    runtime.core.book.views().unwrap()[0].status
}
