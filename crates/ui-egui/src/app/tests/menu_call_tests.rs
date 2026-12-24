//! A menu command with a named call and that call leave the window the same:
//! both reach the owner through the port the call's handler takes.
use super::*;
use quantick_control_wire::orderflow_settings::open_section;

use super::super::menu_bar::MenuCommand::Invoke;
use super::super::menu_bar::{MenuCommand, MenuCommand::Strip, apply_menu_command_on};
use crate::canvas_layout::LAYOUT_PRESETS;
use crate::layout_strip::StripAction::Create;
use quantick_control_handlers::trade::market_by_ticket;
use quantick_control_wire::alerts::open as open_alerts;
use quantick_control_wire::local_invoke::ActionOrigin;
use quantick_control_wire::settings_sections::{DeskAct, SettingsSection};
use quantick_session::tab::layout::pick;
use serde_json::{Value, json};

/// What a case reads back once the click or the call has run.
type Reading = fn(&mut QuantickApp) -> String;

/// One case: the menu command, its call, the call's input, the reading.
type Case = (MenuCommand, &'static str, Value, Reading);

/// Each mapped command next to its call: the click on one window, the call
/// on a twin, the same reading on both, and a reading that moved. A `null`
/// `tab_id` or `pane_id` in a case's input is filled with the active tab and
/// its focused pane.
#[test]
fn a_menu_call_and_its_named_call_leave_the_same_window() {
    let preset = &LAYOUT_PRESETS[2];
    let section = quantick_stores::ui_state::PanelSection::L2;
    let cases: [Case; 9] = [
        (Invoke(open_alerts()), "alerts.open", json!({}), |a| {
            a.surfaces.alerts.is_open().to_string()
        }),
        (
            Invoke(quantick_control_wire::workspace::apply_preset(preset.id)),
            "layout.preset.apply",
            json!({ "preset_id": preset.id }),
            |a| format!("{:?}", a.active_tab().canvas.layout),
        ),
        (Strip(Create), "layout.tab.create", json!({}), |a| {
            format!("{:?}", a.runtime.layout_state().layouts().layouts().len())
        }),
        (
            Invoke(quantick_control_wire::workspace::move_chart(1, 0)),
            "layout.pane.move",
            json!({ "from": "1", "to": "0" }),
            |a| {
                let ids: Vec<_> = a.active_tab().panes().map(|(p, _)| p.id).collect();
                format!("{ids:?}")
            },
        ),
        (
            MenuCommand::ToggleContextCharts,
            "layout.pane.collapse",
            json!({}),
            |a| format!("{:?}", a.active_tab().canvas.folds()),
        ),
        // The desk door; its pickers would raise a native dialog.
        (
            MenuCommand::Desk(DeskAct::OpenSettings(SettingsSection::Display)),
            "settings.open",
            json!({ "section": SettingsSection::Display }),
            |a| format!("{:?}", a.surfaces.settings_window.model_state.shown()),
        ),
        (
            MenuCommand::Invoke(open_section(test_app().0.runtime.tabs.active_id(), section)),
            "orderflow.settings.open",
            json!({ "tab_id": null, "section": section }),
            |a| a.active_tab().tape().settings_panel.is_open().to_string(),
        ),
        (
            MenuCommand::Trade(market_by_ticket(quantick_engine::Side::Buy)),
            "trade.order.place",
            json!({ "side": "buy", "kind": "market", "quantity": "1" }),
            |a| a.active_tab().paper.is_flat().to_string(),
        ),
        (
            MenuCommand::ToggleLayer(ChartLayer::Footprint),
            "layers.visibility.set",
            json!({ "tab_id": null, "pane_id": null, "layer_id": ChartLayer::Footprint.id(), "visible": false }),
            |a| {
                a.focused_pane()
                    .layer_visible(ChartLayer::Footprint, &a.runtime.style)
                    .to_string()
            },
        ),
    ];
    let ctx = egui::Context::default();
    for (ask, capability, mut input, read) in cases {
        let (mut clicked, _, _, _) = test_app();
        let (mut called, _, _, _) = test_app();
        for app in [&mut clicked, &mut called] {
            // Two context charts beside the flow pane, so a move has room.
            pick(app.active_tab_mut(), &LAYOUT_PRESETS[3]);
            // One print, so a market entry has a mark to fill at.
            app.active_tab_mut().ingest_live_trade_at(&trade(1), 1_100);
            run_frame(app, &ctx);
        }
        let before = read(&mut clicked);
        apply_menu_command_on(&mut clicked, &ctx, ask);
        if input.get("tab_id").is_some() {
            input["tab_id"] = json!(called.runtime.tabs.active_id().to_string());
        }
        if input.get("pane_id").is_some() {
            input["pane_id"] = json!(called.focused_pane().id.to_string());
        }
        let answer = called.control_action(capability, 1, ActionOrigin::Human, input);
        assert!(answer.is_ok(), "{capability}: {answer:?}");
        for app in [&mut clicked, &mut called] {
            run_frame(app, &ctx);
        }
        let after = read(&mut clicked);
        assert_ne!(before, after, "{capability}: the click changed nothing");
        let twin = read(&mut called);
        assert_eq!(after, twin, "{capability}: click and call differ");
    }
}

/// The toast once `act` ran by hand with no control access, where every call is
/// refused. A refused indicator add leaves a folded legend folded.
fn refused(act: impl FnOnce(&mut QuantickApp)) -> Option<String> {
    let (mut app, _, _, _) = test_app();
    app.focused_pane_mut().legend_collapsed = true;
    app.gateway_slot().take();
    act(&mut app);
    assert!(app.focused_pane().legend_collapsed);
    app.surfaces.toast.model_state.message().map(str::to_owned)
}

/// These acts never told the trader of a refusal; a trade's is the desk's toast.
#[test]
fn acts_that_never_toast_a_refusal_stay_silent() {
    use crate::app::{control_host::close_widget, drawing_magnet::flip_rail_magnet};
    use crate::replay_view::ReplayAction::{Close, Control};
    use ToolbarAction::{CancelHistory, LoadHistory, OpenDiscipline, OpenIndicatorSettings};
    use ToolbarAction::{LoadOlderCandles, SetLayout, SwitchMarket, ToggleDock};
    use quantick_sources::history_reach::HistoryReach::Hours;
    let preset = SetLayout(&LAYOUT_PRESETS[2]);
    let load = LoadHistory(Hours(2));
    let calls = [preset, load, LoadOlderCandles, CancelHistory, SwitchMarket];
    let windows = [ToggleDock, OpenIndicatorSettings(7), OpenDiscipline];
    for action in calls.into_iter().chain(windows) {
        let toast = refused(|a| a.apply_toolbar_action(action));
        assert_eq!(toast, None, "{action:?}");
    }
    for trade in [ToolbarAction::PaperBuy, ToolbarAction::PaperClose] {
        assert_eq!(refused(|a| a.apply_toolbar_action(trade)), None);
    }
    for action in [Control(ReplayControl::Pause), Close] {
        assert_eq!(refused(|a| a.settle_replay_browser(Some(action))), None);
    }
    assert_eq!(refused(|a| a.apply_tab_action(TabAction::New)), None);
    assert_eq!(refused(|a| flip_rail_magnet(a, true)), None);
    assert_eq!(refused(|a| close_widget(a, "tape")), None);
    assert_eq!(refused(|a| a.take_mark(None)), None);
}

/// The menu's acts, the dock's bell, the recording and an indicator add do tell
/// the trader, in the refusal's own words.
#[test]
fn acts_that_toast_a_refusal_say_its_words() {
    use crate::surfaces::{HostEffect::PaperPanel, PaperPanelEffects, SurfaceResponse};
    use MenuCommand::{SwitchLayoutIndex, ToggleLayer};
    use ToolbarAction::{AddNative, DealRecording, LockNow};
    use quantick_replay::recorder::DealRecordingAction::Start;
    let words = Some("control access is not installed");
    let ctx = egui::Context::default();
    let preset = LAYOUT_PRESETS[2].id;
    let preset = Invoke(quantick_control_wire::workspace::apply_preset(preset));
    let settings = MenuCommand::settings(SettingsSection::Display);
    let layer = ToggleLayer(ChartLayer::Footprint);
    let asks = [preset, settings, layer, SwitchLayoutIndex(0), Strip(Create)];
    for (row, ask) in asks.into_iter().enumerate() {
        let toast = refused(|a| apply_menu_command_on(a, &ctx, ask));
        assert_eq!(toast.as_deref(), words, "menu ask {row}");
    }
    for action in [DealRecording(Start), AddNative("native.ema"), LockNow] {
        let toast = refused(|a| a.apply_toolbar_action(action));
        assert_eq!(toast.as_deref(), words, "{action:?}");
    }
    let bell = PaperPanelEffects {
        open_alerts: true,
        ..Default::default()
    };
    let mut asked = Some(SurfaceResponse::effect_if(true, PaperPanel(bell)));
    let toast = refused(|a| {
        let dock = |ui: &mut egui::Ui| a.settle_dock(ui, asked.take().unwrap());
        let mut pass = ctx.run_ui(Default::default(), dock);
        pass.textures_delta.clear();
    });
    assert_eq!(toast.as_deref(), words, "the bell");
}

/// Ctrl+0 and the older candles row leave a replay's control trace as it was;
/// the same calls from an agent are recorded.
#[test]
fn the_context_toggle_and_older_candles_by_hand_stay_off_a_replays_trace() {
    use quantick_control_wire::{history::load_older_candles, workspace::fold_context};
    use quantick_feed::replay::test_support::detached_link;
    let dir = crate::scratch::ScratchDir::new("hand-fold-trace");
    let session = recording_at(&dir);
    let sidecar = quantick_control_host::trace::ReplayTraceFile::path_for(&session.path);
    let (mut app, _commands) = app_with_history(12);
    pick(app.active_tab_mut(), &LAYOUT_PRESETS[3]);
    crate::shell::play_detached(app.active_tab_mut(), detached_link(session));
    let ctx = egui::Context::default();
    let traced = || std::fs::read_to_string(&sidecar).unwrap_or_default();

    for folded in [true, false] {
        apply_menu_command_on(&mut app, &ctx, MenuCommand::ToggleContextCharts);
        assert_eq!(app.active_tab().canvas.folds().0, folded);
    }
    app.apply_toolbar_action(ToolbarAction::LoadOlderCandles);
    assert_eq!(traced(), "", "the hand's clicks");

    let calls = [
        fold_context(true),
        fold_context(false),
        load_older_candles(),
    ];
    for call in calls {
        let id = call.id;
        _ = app.run_hook_action(call, ActionOrigin::Remote);
        assert!(traced().contains(id), "an agent's {id} is recorded");
    }
}
