use super::*;
use quantick_alerts::*;
use quantick_engine::bar_registry::definitions::TICK;

fn spec(target: TargetRef) -> AlertSpec {
    AlertSpec {
        version: FORMAT_VERSION,
        id: AlertId(0),
        name: "Price alert".into(),
        market: MarketRef {
            source: SourceContext::Live {
                feed: "fixture".into(),
            },
            symbol: "TEST".into(),
            aggregation: "tick:10".into(),
        },
        conditions: vec![Predicate {
            operator: Operator::CrossingUp,
            target,
        }],
        frequency: Frequency::Once,
        expiration: Expiration::Never,
        message: "Crossed".into(),
        notification: Notification {
            popup: false,
            toast: true,
            sound: None,
            sound_seconds: None,
        },
    }
}

#[test]
fn alert_document_roundtrip() {
    let dir = crate::scratch::ScratchDir::new("alerts-roundtrip");
    let path = dir.join(ALERTS_FILE);
    let mut runtime = AlertRuntime::open(path.clone(), 0);
    let target = DurableDrawingRef {
        workspace: "workspace".into(),
        origin: "document-a".into(),
        pane: "pane".into(),
        drawing: 1,
        incarnation: "mark-a".into(),
    };
    let created = runtime
        .command(
            AlertCommand::Create(spec(TargetRef::Drawing(target.clone()))),
            1,
        )
        .unwrap();
    runtime
        .command(
            AlertCommand::Pause {
                id: created.id.unwrap(),
                expected_revision: created.revision,
            },
            2,
        )
        .unwrap();
    let reopened = AlertRuntime::open(path.clone(), 3);
    assert_eq!(
        reopened.book.document().unwrap(),
        runtime.book.document().unwrap()
    );
    let view = reopened.book.views().unwrap().remove(0);
    assert_eq!(view.status, AlertStatus::Paused);
    assert_eq!(
        view.spec.conditions[0].target,
        TargetRef::Drawing(target.clone())
    );
    let mut overlapping = target.clone();
    overlapping.origin = "document-b".into();
    assert!(quantick_workspace::drawing_identity::resolve(&target, [&overlapping]).is_err());
    assert!(quantick_workspace::drawing_identity::resolve(&target, [&target, &target]).is_err());
    std::fs::write(
        &path,
        "version = 0\nnext_id = 1\nnext_event_sequence = 1\ndefinitions = []\nhistory = []\n",
    )
    .unwrap();
    let mut legacy = AlertRuntime::open(path.clone(), 4);
    assert_eq!(legacy.error, Some(AlertError::UnsupportedVersion(0)));
    assert!(
        legacy
            .command(AlertCommand::Create(spec(TargetRef::Value(1.0))), 4)
            .is_err()
    );
    assert!(
        std::fs::read_to_string(&path)
            .unwrap()
            .starts_with("version = 0")
    );
    std::fs::write(&path, "broken").unwrap();
    assert!(legacy.reload(5).is_err());
}

#[test]
fn failed_alert_save_does_not_publish_a_definition() {
    let dir = crate::scratch::ScratchDir::new("alerts-write-refusal");
    let mut runtime = AlertRuntime::open(dir.join("absent").join(ALERTS_FILE), 0);
    assert!(
        runtime
            .command(AlertCommand::Create(spec(TargetRef::Value(1.0))), 1)
            .is_err()
    );
    assert!(runtime.book.views().unwrap().is_empty());
    assert!(runtime.error.is_some());
    assert_eq!(runtime.views().unwrap_err(), runtime.error.clone().unwrap());
    assert_eq!(
        runtime.history(0, 10).unwrap_err(),
        runtime.error.clone().unwrap()
    );
    runtime.reload(2).unwrap();
    assert!(runtime.views().unwrap().is_empty());
    assert!(runtime.history(0, 10).unwrap().is_empty());
}

/// C8: the live connection is the live feed's fact. A replay plays from its
/// recording, so a dropped live link never suspends a replay alert.
#[test]
fn replay_source_ignores_a_live_disconnect() {
    let status = |replay: Option<(&std::path::Path, bool)>| {
        let dir = crate::scratch::ScratchDir::new("alerts-cache-source");
        let mut runtime = AlertRuntime::open(dir.join(ALERTS_FILE), 0);
        let mut series = quantick_chart::state::ChartState::new(TICK.of(10));
        // A priced series: an empty one is unavailable for want of a price.
        series.ingest_live(&quantick_engine::Trade {
            agg_id: 1,
            timestamp_ms: 1_000,
            price: rust_decimal::Decimal::ONE_HUNDRED,
            quantity: rust_decimal::Decimal::ONE,
            side: quantick_engine::Side::Buy,
        });
        let mut rule = spec(TargetRef::Value(1.0));
        rule.market.aggregation = series.spec().to_config_string();
        if let Some((path, _)) = replay {
            rule.market.source = SourceContext::Replay {
                recording: path.to_string_lossy().into_owned(),
            };
        }
        runtime.command(AlertCommand::Create(rule), 1).unwrap();
        let mut cache = Cache::default();
        cache.begin();
        cache.source(Source {
            feed: "fixture",
            symbol: "TEST",
            generation: 0,
            connected: false,
            hydrating: false,
            replay,
        });
        let facts = PaneFacts {
            id: 1,
            series: &series,
            drawing_revision: 0,
            drawings: std::iter::empty(),
            prefix_slots: 0,
            hydrating: false,
        };
        cache.pane(&mut runtime, facts, None, || 2, 2);
        cache.end(&mut runtime, 2, 2);
        runtime.book.views().unwrap().remove(0).status
    };
    let inactive = AlertStatus::Suspended(Unavailable::SourceInactive);
    assert_eq!(status(None), inactive, "a dropped live feed suspends");
    let recording = std::path::Path::new("session.qtr");
    assert_eq!(status(Some((recording, true))), AlertStatus::Monitoring);
    assert_eq!(
        status(Some((recording, false))),
        AlertStatus::Suspended(Unavailable::ReplayPaused)
    );
}

mod delivery {
    use super::*;
    use crate::script_alarms::{FiredAlert, Raised, ScriptAlarm};
    use quantick_alerts::delivery::{AlertSink, AlertState};
    use quantick_alerts::sound::{AlertSound, Cue};
    use std::{cell::RefCell, rc::Rc};

    type Batches = Rc<RefCell<Vec<Vec<Cue>>>>;

    struct Sounds {
        batches: Batches,
        fail: bool,
    }
    impl AlertSink for Sounds {
        fn play(&mut self, cues: &[Cue]) -> Result<(), &'static str> {
            self.batches.borrow_mut().push(cues.to_vec());
            if self.fail {
                Err("test device refusal")
            } else {
                Ok(())
            }
        }
    }

    fn audio(fail: bool) -> (AlertState, Batches) {
        let batches = Batches::default();
        let sink = Sounds {
            batches: batches.clone(),
            fail,
        };
        let state = AlertState {
            alerts: Box::new(sink),
            alert_failure: None,
        };
        (state, batches)
    }

    /// A runtime whose `rules` each fired once on one committed close.
    fn fired(dir: &crate::scratch::ScratchDir, rules: Vec<AlertSpec>) -> AlertRuntime {
        let mut runtime = AlertRuntime::open(dir.join(ALERTS_FILE), 0);
        for mut rule in rules {
            rule.conditions[0].operator = Operator::GreaterThan;
            runtime.command(AlertCommand::Create(rule), 1).unwrap();
        }
        let market = spec(TargetRef::Value(1.0)).market;
        let input = AlertInput {
            market: &market,
            utc_ms: 2,
            session_ms: 2,
            bar: BarIdentity {
                epoch: 1,
                sequence: 0,
            },
            kind: ObservationKind::CommittedClose,
            coordinate: 0.0,
            price: 10.0,
            availability: Ok(()),
            drawings: &[],
        };
        runtime.book.evaluate(&input, &mut runtime.events);
        runtime
    }

    fn rule(toast: bool, popup: bool, sound: Option<&str>) -> AlertSpec {
        let mut rule = spec(TargetRef::Value(1.0));
        rule.notification = Notification {
            popup,
            toast,
            sound: sound.map(str::to_owned),
            sound_seconds: None,
        };
        rule
    }

    fn outcomes(runtime: &AlertRuntime) -> Vec<(bool, DeliveryOutcome)> {
        let history = runtime.book.history(0, 10).unwrap();
        (history.iter())
            .map(|event| (event.spec.notification.sound.is_some(), event.delivery))
            .collect()
    }

    /// One batch per frame, strategy cues first and deduplicated. A refused
    /// batch fails only the events that carried a sound.
    #[test]
    fn a_shared_sound_batch_fails_only_the_sound_bearing_events() {
        for fail in [false, true] {
            let dir = crate::scratch::ScratchDir::new("alerts-delivery-batch");
            let rules = vec![rule(false, false, Some("beep")), rule(false, false, None)];
            let mut runtime = fired(&dir, rules);
            let (mut audio, batches) = audio(fail);
            let strategy = Cue::new(AlertSound::Question, None);
            let notices = runtime.deliver(&mut audio, [strategy, strategy]);
            let beep = Cue::new(AlertSound::Beep, None);
            assert_eq!(*batches.borrow(), vec![vec![strategy, beep]], "fail={fail}");
            let failed = if fail {
                DeliveryOutcome::Failed
            } else {
                DeliveryOutcome::Delivered
            };
            let expected = vec![(true, failed), (false, DeliveryOutcome::Delivered)];
            assert_eq!(outcomes(&runtime), expected, "fail={fail}");
            let refusal = "no alarm sound was played: test device refusal";
            let expected: Vec<_> = (fail.then(|| Notice::Toast(refusal.to_owned())))
                .into_iter()
                .collect();
            assert_eq!(notices, expected, "fail={fail}");
        }
    }

    /// A firing that cannot be persisted notifies nobody; the storage error
    /// is the one notice.
    #[test]
    fn an_unpersisted_firing_fails_every_event_and_notifies_nothing() {
        let dir = crate::scratch::ScratchDir::new("alerts-delivery-unpersisted");
        let mut runtime = fired(
            &dir,
            vec![rule(true, true, Some("beep")), rule(true, false, None)],
        );
        runtime.store.path = dir.join("absent").join(ALERTS_FILE);
        let (mut audio, batches) = audio(false);
        let notices = runtime.deliver(&mut audio, []);
        assert!(batches.borrow().is_empty(), "no alert sound plays");
        let failed = DeliveryOutcome::Failed;
        assert_eq!(outcomes(&runtime), vec![(true, failed), (false, failed)]);
        let [Notice::Toast(storage)] = notices.as_slice() else {
            panic!("only the storage error: {notices:?}");
        };
        assert!(storage.starts_with("Alert storage: "), "{storage}");
    }

    #[test]
    fn toast_and_popup_flags_become_notices_in_event_order() {
        let dir = crate::scratch::ScratchDir::new("alerts-delivery-notices");
        let rules = vec![
            rule(true, true, None),
            rule(false, true, None),
            rule(false, false, None),
        ];
        let mut runtime = fired(&dir, rules);
        let (mut audio, _) = audio(false);
        let notices = runtime.deliver(&mut audio, []);
        let popup = Notice::Popup {
            title: "Price alert".to_owned(),
            message: "Crossed".to_owned(),
        };
        let toast = Notice::Toast("Price alert: Crossed".to_owned());
        assert_eq!(notices, vec![toast, popup.clone(), popup]);
    }

    /// A script alarm is recorded for the journal; its ring sounds one default
    /// cue after the strategy cues and its toast leads.
    #[test]
    fn a_script_ring_sounds_one_default_cue_and_toasts_first() {
        let dir = crate::scratch::ScratchDir::new("alerts-delivery-script");
        let mut runtime = fired(&dir, vec![rule(true, false, None)]);
        let raised = |title: &str| Raised {
            source: SourceContext::Live {
                feed: "fixture".into(),
            },
            symbol: "TEST".into(),
            chart: "1m".into(),
            alarm: ScriptAlarm {
                tag: 1,
                indicator: "Script".into(),
                bar_close_ms: 1,
                alert: FiredAlert {
                    title: title.into(),
                    message: title.into(),
                },
            },
        };
        let (mut audio, batches) = audio(false);
        let strategy = Cue::new(AlertSound::Question, None);
        let frame = runtime.deliver_frame(&mut audio, [raised("a"), raised("b")], [strategy], 7, 0);
        let sequences: Vec<_> = frame
            .scripts
            .iter()
            .map(|entry| (entry.sequence, entry.utc_ms))
            .collect();
        assert_eq!(sequences, vec![(1, 7), (2, 7)]);
        assert_eq!(*batches.borrow(), vec![vec![strategy, Cue::default()]]);
        let ring = Notice::Toast("TEST 1m · Script: b (+1)".to_owned());
        let alert = Notice::Toast("Price alert: Crossed".to_owned());
        assert_eq!(frame.notices, vec![ring, alert]);
        let quiet = runtime.deliver_frame(&mut audio, [raised("c")], [], 8, 1);
        assert_eq!(quiet.notices, vec![], "inside the ring gap nothing sounds");
        assert_eq!(batches.borrow().len(), 1);
    }
}
