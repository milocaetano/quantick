use super::*;
use crate::Model as _;
use quantick_alerts::{AlertBook, SourceContext, sound};

pub(super) fn context() -> Context {
    Context {
        market: MarketRef {
            source: SourceContext::Live {
                feed: "fixture".into(),
            },
            symbol: "TEST".into(),
            aggregation: "tick:100".into(),
        },
        price: Some(100.0),
        utc_ms: 1_800_000_000_000,
        display_offset_minutes: 0,
        drawings: vec![],
    }
}

pub(super) fn opened_draft() -> State {
    let mut state = State::default();
    Model::update(
        &mut state,
        Intent::Apply(Box::new(Request {
            open: true,
            ..Request::default()
        })),
    );
    Model::update(
        &mut state,
        Intent::Create {
            context: Box::new(context()),
            target: None,
        },
    );
    state
}

fn edit(state: &mut State, change: impl FnOnce(&mut Draft)) {
    let mut draft = state.draft().cloned().expect("a draft is open");
    change(&mut draft);
    Model::update(state, Intent::Edit(Box::new(draft)));
}

#[test]
fn a_new_alert_sounds_the_default_clip_cut() {
    let state = opened_draft();
    let cue = state.draft().unwrap().spec.notification.cue();
    let clip = sound::AlertSound::from_token("short-beep").unwrap();
    assert_eq!(cue, Some(sound::Cue::cut_after(clip, 2)));
}

#[test]
fn alert_editor_workflows() {
    let book = AlertBook::default();
    let mut state = opened_draft();
    edit(&mut state, |draft| {
        draft.spec.message = "Preserve me".into();
        draft.subview = Subview::Notifications;
        draft.spec.notification.sound = Some(sound::AlertSound::Beep.token().into());
        draft.subview = Subview::Conditions;
        draft.spec.frequency = Frequency::PerBarClose;
    });
    let draft = state.draft().unwrap();
    assert!(book.validate(&draft.spec).is_ok());
    assert_eq!(draft.spec.message, "Preserve me");
    Model::update(
        &mut state,
        Intent::SettleCommand(Err("Disk is full".into())),
    );
    assert_eq!(state.draft().unwrap().spec.message, "Preserve me");
    assert_eq!(state.error(), Some("Disk is full"));
    Model::update(&mut state, Intent::SettleCommand(Ok(())));
    assert!(state.draft().is_none());
}

#[test]
fn escape_leaves_confirmation_then_draft_then_manager() {
    let mut state = opened_draft();
    edit(&mut state, |draft| {
        draft.revision = Some(3);
        draft.spec.id = AlertId(7);
        draft.confirming_delete = true;
    });
    Model::update(&mut state, Intent::Escape);
    assert!(!state.draft().unwrap().confirming_delete);
    Model::update(&mut state, Intent::Escape);
    assert!(state.draft().is_none());
    assert!(
        state.is_open(),
        "Escape returns to the manager before closing it"
    );
    Model::update(&mut state, Intent::Escape);
    assert!(!state.is_open());
}

#[test]
fn delete_and_save_ask_the_host_and_wait() {
    let mut state = opened_draft();
    edit(&mut state, |draft| {
        draft.revision = Some(3);
        draft.spec.id = AlertId(7);
    });
    let effects = Model::update(&mut state, Intent::ConfirmDelete);
    let delete = AlertCommand::Delete {
        id: AlertId(7),
        expected_revision: 3,
    };
    assert_eq!(effects.invoke, Some(invoke(delete)));
    assert!(
        effects.request.is_none(),
        "a command asks the host nothing else"
    );
    assert!(state.draft().unwrap().waiting);
    Model::update(&mut state, Intent::SettleCommand(Err("busy".into())));
    assert!(!state.draft().unwrap().waiting);
    let edit = Model::update(&mut state, Intent::Submit).invoke;
    let Some(edit) = edit else {
        panic!("a submit on a saved draft edits it: {edit:?}");
    };
    assert_eq!(edit.id, quantick_control_wire::alerts::EDIT);
    assert_eq!(edit.input["expected_revision"], 3, "at the draft's revision");
    assert_eq!(edit.input["spec"]["id"], 7);
    let pause = AlertCommand::Pause {
        id: AlertId(7),
        expected_revision: 3,
    };
    let command = Model::update(&mut state, Intent::Command(Box::new(pause.clone()))).invoke;
    assert_eq!(command, Some(invoke(pause)));
}

#[test]
fn alert_target_resolution_keeps_operators_compatible() {
    for (kind, initial, expected) in [
        (TargetKind::Channel, Operator::Crossing, Operator::Entering),
        (
            TargetKind::Rectangle,
            Operator::Crossing,
            Operator::GreaterThan,
        ),
        (
            TargetKind::Rectangle,
            Operator::LessThan,
            Operator::LessThan,
        ),
    ] {
        let selector = DrawingSelector {
            tab_id: 1,
            pane_id: 2,
            drawing_id: 3,
        };
        let target = DurableDrawingRef {
            workspace: "w".into(),
            origin: "o".into(),
            pane: "p".into(),
            drawing: 3,
            incarnation: "i".into(),
        };
        let mut chart = context();
        chart.drawings.push(DrawingChoice {
            selector,
            target: None,
            kind,
            name: "Region fixture".into(),
        });
        let mut state = State::default();
        Model::update(
            &mut state,
            Intent::Create {
                context: Box::new(chart),
                target: None,
            },
        );
        edit(&mut state, |draft| {
            draft.spec.conditions[0].operator = initial
        });
        let effects = Model::update(&mut state, Intent::Resolve { index: 0, selector });
        assert_eq!(effects.request.unwrap().resolve, Some(selector));
        Model::update(&mut state, Intent::SettleTarget(Ok(target.clone())));
        let condition = &state.draft().unwrap().spec.conditions[0];
        assert_eq!(condition.target, TargetRef::Drawing(target));
        assert_eq!(condition.operator, expected);
    }
}

#[test]
fn host_owned_requests_are_refused_and_drawing_opens_wait_for_a_chart() {
    let mut state = State::default();
    Model::update(
        &mut state,
        Intent::Apply(Box::new(Request {
            locate: Some(DurableDrawingRef {
                workspace: "w".into(),
                origin: "o".into(),
                pane: "p".into(),
                drawing: 1,
                incarnation: "i".into(),
            }),
            ..Request::default()
        })),
    );
    assert_eq!(state.error(), Some("Unavailable"));
    Model::update(&mut state, Intent::OpenDrawing(None));
    assert!(state.is_editing());
    Model::update(&mut state, Intent::CloseManager);
    assert!(state.is_open(), "an editor keeps the manager open");
    Model::update(&mut state, Intent::ConsumePending(None));
    assert_eq!(
        state.error(),
        Some("Open a chart before creating an alert.")
    );
    Model::update(&mut state, Intent::OpenDrawing(None));
    Model::update(
        &mut state,
        Intent::ConsumePending(Some(Box::new(context()))),
    );
    assert_eq!(state.draft().unwrap().spec.name, "TEST price alert");
}

#[test]
fn editing_a_saved_alert_restores_its_custom_expiry() {
    let mut spec = opened_draft().draft().unwrap().spec.clone();
    spec.expiration = Expiration::At {
        utc_ms: 1_800_000_000_000,
        display_offset_minutes: -180,
    };
    let mut state = State::default();
    Model::update(
        &mut state,
        Intent::EditExisting {
            spec: Box::new(spec),
            revision: 5,
            context: None,
        },
    );
    let draft = state.draft().unwrap();
    assert_eq!((draft.revision, draft.expiration_choice), (Some(5), 4));
    assert!(!draft.confirming_delete);
    assert_eq!(draft.context.display_offset_minutes, -180);
}

fn settled(state: &mut State, change: impl FnOnce(&mut Draft)) -> Draft {
    edit(state, change);
    let mut draft = state.draft().cloned().expect("a draft is open");
    draft.settle_expiration(&AlertBook::default(), true);
    draft
}

#[test]
fn an_invalid_custom_date_blocks_submit_until_the_choice_moves_away() {
    let book = AlertBook::default();
    let mut state = opened_draft();
    let invalid = settled(&mut state, |draft| {
        draft.expiration_choice = CUSTOM_EXPIRATION;
        draft.custom_date = "2027-13-45".into();
    });
    assert_eq!(
        invalid.expiration_error.as_deref(),
        Some(INVALID_CUSTOM_DATE)
    );
    assert!(!invalid.can_submit(&book), "an invalid date blocks submit");
    Model::update(&mut state, Intent::Edit(Box::new(invalid)));
    let never = settled(&mut state, |draft| draft.expiration_choice = 0);
    assert_eq!(
        never.expiration_error, None,
        "leaving Custom clears the error"
    );
    assert_eq!(never.spec.expiration, Expiration::Never);
    assert!(never.can_submit(&book));
}

#[test]
fn a_custom_expiry_index_round_trips_through_a_saved_alert() {
    assert_eq!(EXPIRATION_LABELS[CUSTOM_EXPIRATION], "Custom");
    assert_eq!(choice_of(0, 1), quantick_alerts::ExpirationChoice::Never);
    let mut state = opened_draft();
    let custom = settled(&mut state, |draft| {
        draft.expiration_choice = CUSTOM_EXPIRATION;
        draft.custom_date = "2027-03-15".into();
        draft.custom_hour = 13;
        draft.custom_minute = 45;
    });
    assert_eq!(custom.expiration_error, None);
    let mut reopened = State::default();
    Model::update(
        &mut reopened,
        Intent::EditExisting {
            spec: Box::new(custom.spec.clone()),
            revision: 1,
            context: Some(Box::new(context())),
        },
    );
    let reopened = reopened.draft().unwrap();
    assert_eq!(
        (
            reopened.expiration_choice,
            reopened.custom_date.as_str(),
            reopened.custom_hour,
            reopened.custom_minute,
        ),
        (CUSTOM_EXPIRATION, "2027-03-15", 13, 45)
    );
}

#[test]
fn relative_expirations_resolve_on_the_context_clock() {
    let now = context().utc_ms;
    let tz = quantick_engine::civil::TzOffset::new(0);
    for (index, cutoff) in [
        (
            1,
            quantick_engine::civil::CivilDate::from_ms(now, tz).end_ms(tz),
        ),
        (2, now + 7 * 86_400_000),
    ] {
        let draft = settled(&mut opened_draft(), |draft| draft.expiration_choice = index);
        assert_eq!(
            draft.spec.expiration,
            Expiration::At {
                utc_ms: cutoff,
                display_offset_minutes: 0,
            },
            "{}",
            EXPIRATION_LABELS[index]
        );
    }
}

#[test]
fn added_and_retargeted_conditions_compare_against_the_chart_price() {
    let mut state = opened_draft();
    edit(&mut state, |draft| {
        draft.spec.conditions[0].operator = Operator::Entering;
        draft.retarget_value(0);
        draft.add_condition();
    });
    let conditions = &state.draft().unwrap().spec.conditions;
    let operators: Vec<_> = conditions.iter().map(|c| c.operator).collect();
    let targets: Vec<_> = conditions.iter().map(|c| c.target.clone()).collect();
    assert_ne!(
        operators[0],
        Operator::Entering,
        "a region operator leaves a value"
    );
    assert_eq!(
        operators,
        [
            quantick_alerts::operators::for_target(Operator::Entering, TargetKind::Value),
            Operator::Crossing,
        ]
    );
    assert_eq!(targets, [TargetRef::Value(100.0), TargetRef::Value(100.0)]);
}

#[test]
fn closing_the_editor_drops_the_draft_unless_storage_keeps_it() {
    for (keep_draft, open) in [(false, true), (true, false)] {
        let mut state = opened_draft();
        Model::update(&mut state, Intent::CloseEditor { keep_draft });
        assert_eq!(state.draft().is_some(), keep_draft, "{keep_draft}");
        assert_eq!(state.is_open(), open, "{keep_draft}");
    }
}

#[test]
fn the_list_filters_by_the_chart_symbol_and_the_search() {
    let mut book = AlertBook::default();
    let mut spec = opened_draft().draft().unwrap().spec.clone();
    for (name, symbol) in [("one", "TEST"), ("two", "OTHER"), ("three", "TEST")] {
        spec.name = name.into();
        spec.market.symbol = symbol.into();
        book.command(AlertCommand::Create(spec.clone()), 0).unwrap();
    }
    let mut state = State::default();
    let names = |state: &State, symbol| -> Vec<String> {
        let listed = state.listed(book.views().unwrap(), symbol);
        listed.into_iter().map(|view| view.spec.name).collect()
    };
    assert_eq!(names(&state, Some("TEST")), ["one", "two", "three"]);
    Model::update(&mut state, Intent::CurrentAsset(true));
    assert_eq!(names(&state, Some("TEST")), ["one", "three"]);
    assert!(names(&state, None).is_empty(), "no chart, no current asset");
    Model::update(&mut state, Intent::Search("thr".into()));
    Model::update(&mut state, Intent::NewestFirst(true));
    assert_eq!(names(&state, Some("TEST")), ["three"]);
}

#[test]
fn a_removal_runs_only_after_its_confirmation() {
    let (one, two) = ((AlertId(1), 2), (AlertId(3), 1));
    let single = AlertCommand::Delete {
        id: one.0,
        expected_revision: one.1,
    };
    let many = AlertCommand::DeleteMany(vec![one, two]);
    for (removal, command) in [
        (Removal::Row(one.0, one.1), single),
        (Removal::Listed(vec![one, two]), many.clone()),
        (Removal::All(vec![one, two]), many),
    ] {
        let mut state = State::default();
        Model::update(
            &mut state,
            Intent::Fixture {
                subview: None,
                history: false,
            },
        );
        for keep in [Intent::KeepRemoval, Intent::Search("a".into())] {
            let asked = Model::update(&mut state, Intent::AskRemoval(removal.clone()));
            assert_eq!(asked.invoke, None, "{removal:?}");
            Model::update(&mut state, keep);
            let effects = Model::update(&mut state, Intent::ConfirmRemoval);
            assert_eq!(effects.invoke, None, "{removal:?}");
            assert!(state.is_open(), "{removal:?}");
        }
        Model::update(&mut state, Intent::AskRemoval(removal.clone()));
        let effects = Model::update(&mut state, Intent::ConfirmRemoval);
        assert_eq!(effects.invoke, Some(invoke(command)), "{removal:?}");
        assert_eq!(state.removal(), None, "{removal:?}");
    }
}

#[test]
fn a_row_offers_the_action_its_status_takes() {
    let (id, expected_revision) = (AlertId(7), 3);
    for (status, expected) in [
        (
            AlertStatus::Monitoring,
            Some((
                "Pause",
                AlertCommand::Pause {
                    id,
                    expected_revision,
                },
            )),
        ),
        (
            AlertStatus::Paused,
            Some((
                "Resume",
                AlertCommand::Resume {
                    id,
                    expected_revision,
                },
            )),
        ),
        (
            AlertStatus::Completed,
            Some((
                "Rearm",
                AlertCommand::Rearm {
                    id,
                    expected_revision,
                },
            )),
        ),
        (AlertStatus::Expired, None),
    ] {
        assert_eq!(
            status_command(status, id, expected_revision),
            expected,
            "{status:?}"
        );
    }
}

/// The list limited to a drawing shows its alerts alone, until the trader
/// asks for all of them or closes the list.
#[test]
fn a_drawing_list_shows_only_that_drawings_alerts() {
    let target = DurableDrawingRef {
        workspace: "w".into(),
        origin: "o".into(),
        pane: "p".into(),
        drawing: 1,
        incarnation: "i".into(),
    };
    let mut book = AlertBook::default();
    for watched in [TargetRef::Value(1.0), TargetRef::Drawing(target.clone())] {
        let mut spec = opened_draft().draft().unwrap().spec.clone();
        spec.conditions[0].target = watched;
        book.command(AlertCommand::Create(spec), 0).unwrap();
    }
    for leave in [Intent::ShowEveryDrawing, Intent::Close] {
        let row = format!("{leave:?}");
        let mut state = State::default();
        Model::update(&mut state, Intent::Search("kept out".into()));
        Model::update(&mut state, Intent::ListDrawing(target.clone()));
        let listed = state.listed(book.views().unwrap(), None);
        assert_eq!(listed.len(), 1, "{row}");
        assert!(listed[0].spec.uses_drawing(&target), "{row}");
        Model::update(&mut state, leave);
        assert_eq!(state.listed(book.views().unwrap(), None).len(), 2, "{row}");
    }
}

/// The bell closes the list it finds open; a closed one it leaves to the host
/// to open, and an editor keeps its draft.
#[test]
fn the_bell_closes_an_open_list_and_leaves_an_editor_alone() {
    let mut listed = State::default();
    Model::update(&mut listed, Intent::Apply(Box::new(Request::opening())));
    Model::update(&mut listed, Intent::AskRemoval(Removal::All(Vec::new())));
    let mut waiting = State::default();
    Model::update(&mut waiting, Intent::OpenDrawing(None));
    let rows = [
        ("closed", State::default(), true, false),
        ("list", listed, false, false),
        ("editor", opened_draft(), false, true),
        ("pending drawing", waiting, false, true),
    ];
    for (row, state, asks_to_open, stays_open) in rows {
        let drafted = state.draft().cloned();
        let mut surface = crate::Adapter::<Model, (), ()>::new((), |_| ());
        surface.model_state = state;
        assert_eq!(surface.press_bell(), asks_to_open, "{row}");
        assert_eq!(surface.is_open(), stays_open, "{row}");
        assert_eq!(surface.model_state.draft(), drafted.as_ref(), "{row}");
        assert_eq!(surface.model_state.removal(), None, "{row}");
    }
}
