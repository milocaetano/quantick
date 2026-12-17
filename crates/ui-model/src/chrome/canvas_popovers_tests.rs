use super::*;
use crate::Model as _;
#[test]
fn canvas_popovers_have_one_owner_across_toolbar_refresh() {
    use crate::chrome_toolbar as toolbar;
    let words = quantick_paper::desk::EntryTexts {
        face: String::new(),
        label: String::new(),
        hover: String::new(),
    };
    let snapshot = toolbar::Snapshot {
        capsule: toolbar::Capsule {
            tree: quantick_workspace::canvas::LAYOUT_PRESETS[0].tree.clone(),
            workspace: "Default".into(),
            colour: None,
            unsaved: false,
            marks: Default::default(),
            revert: toolbar::RevertSlot::Empty,
            menu_open: false,
            door_open: false,
            door_hover: String::new(),
        },
        market: ('B', "Fixture".into()),
        replay: None,
        deal_recording: None,
        focused_bars: <&quantick_engine::bar_registry::BarDefinition>::from(
            quantick_engine::BarKind::Tick,
        )
        .default_config(),
        history: toolbar::HistoryButton {
            main: Default::default(),
            status: quantick_sources::history_run::RunStatus::Idle,
            tz: Default::default(),
        },
        history_candles: 0,
        older_candles: quantick_sources::candles::OlderCandles::NotArrivedYet,
        capabilities: quantick_sources::config::ProviderKind::Binance.capabilities(),
        dock_visible: false,
        discipline: None,
        paper: quantick_paper::desk::TradeBar {
            blocked: None,
            rule_locked: false,
            buy: words.clone(),
            sell: words,
            close: None,
            reverse_hover: String::new(),
            notice: None,
        },
    };
    let mut toolbar = toolbar::State::default();
    let mut popovers = State::default();
    for open in [true, false, true] {
        Model::update(&mut popovers, Intent::SetAddOpen(open));
        Model::update(&mut popovers, Intent::SetLayoutOpen(open));
        toolbar::Model::update(
            &mut toolbar,
            toolbar::Intent::Refresh(Box::new(snapshot.clone())),
        );
        assert_eq!(
            popovers.projection(),
            Projection {
                add_open: open,
                layout_open: open
            }
        );
    }
    assert_eq!(
        toolbar::Model::update(
            &mut toolbar,
            toolbar::Intent::Actions(vec![toolbar::Action::SaveWorkspace])
        ),
        toolbar::Effects(vec![toolbar::Effect::Action(
            toolbar::Action::SaveWorkspace
        )])
    );
}
#[test]
fn capsule_toggles_and_dismissal_use_cached_state() {
    use crate::layout_picker::{Seen, Target};
    let flow = quantick_workspace::canvas::preset("flow");
    let charts = quantick_workspace::canvas::preset("charts-2");
    let mut state = State::default();
    Model::update(&mut state, Intent::ToggleLayout);
    assert!(state.projection().layout_open);
    Model::update(&mut state, Intent::Layout(Seen::default()));
    assert!(state.projection().layout_open);
    let outside = Seen {
        outside: true,
        ..Seen::default()
    };
    Model::update(&mut state, Intent::Layout(outside));
    assert!(!state.projection().layout_open);
    Model::update(&mut state, Intent::ToggleLayout);
    let over = charts.map(Target::Cell);
    let press = Seen {
        current: flow,
        over,
        press: true,
        ..Seen::default()
    };
    Model::update(&mut state, Intent::Layout(press));
    let release = Seen {
        release: true,
        ..press
    };
    assert_eq!(
        Model::update(&mut state, Intent::Layout(release)),
        Effects(Some(CanvasCommand::PickLayout {
            preset_id: "charts-2".to_owned()
        }))
    );
    assert!(state.projection().layout_open, "the pick confirms first");
    assert!(state.picker().changed.is_some());
    Model::update(&mut state, Intent::SetLayoutOpen(false));
    assert_eq!(state.picker(), &crate::layout_picker::State::default());
    let staged = Intent::StageLayout("pick=charts-2".to_owned(), flow, 5);
    assert!(Model::update(&mut state, staged).0.is_some());
    assert!(state.picker().held && state.projection().layout_open);
    let pressed = Intent::StageLayout("press=charts-3".to_owned(), flow, 5);
    Model::update(&mut state, pressed);
    let cell = quantick_workspace::canvas::preset("charts-3").map(Target::Cell);
    assert_eq!((state.picker().hover, state.picker().pressed), (cell, cell));
    Model::update(&mut state, Intent::Layout(Seen::default()));
    assert_eq!(
        state.picker().pressed,
        cell,
        "a staged press outlives a still pointer"
    );
    Model::update(&mut state, Intent::ToggleAdd);
    assert!(state.projection().add_open);
    Model::update(&mut state, Intent::ToggleAdd);
    assert!(!state.projection().add_open);
}
#[test]
fn home_closes_layout_without_closing_add() {
    let mut state = State::default();
    Model::update(&mut state, Intent::SetAddOpen(true));
    Model::update(&mut state, Intent::SetLayoutOpen(true));
    Model::update(&mut state, Intent::ToolbarHidden);
    assert_eq!(
        state.projection(),
        Projection {
            add_open: true,
            layout_open: false
        }
    );
}
#[test]
fn add_dismissals_and_unavailable_rows_never_emit_an_action() {
    let mut state = State::default();
    let widget = &quantick_workspace::canvas::WIDGETS[0];
    for (outside, escaped) in [(true, false), (false, true)] {
        Model::update(&mut state, Intent::SetAddOpen(true));
        assert_eq!(
            Model::update(
                &mut state,
                Intent::Pick {
                    widget,
                    available: false
                }
            ),
            Effects::default()
        );
        assert!(state.projection().add_open);
        Model::update(&mut state, Intent::DismissAdd { outside, escaped });
        assert!(!state.projection().add_open);
    }
    Model::update(&mut state, Intent::ToggleAdd);
    assert_eq!(
        Model::update(
            &mut state,
            Intent::Pick {
                widget,
                available: true
            }
        ),
        Effects(Some(CanvasCommand::add_widget(widget)))
    );
    assert!(!state.projection().add_open);
    assert_eq!(
        Model::update(
            &mut state,
            Intent::Pick {
                widget,
                available: true
            }
        ),
        Effects::default()
    );
}
