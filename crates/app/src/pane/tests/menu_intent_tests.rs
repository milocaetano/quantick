//! The menus' one apply site: an intent in, the pane's state out — and, for
//! the drawing section, the intent a real click on the menu produces.

use std::cell::RefCell;

use quantick_orderflow::LaneWindow;

use super::*;
use crate::drawings::DrawingId;
use crate::pane::menus::{PaneMenuHosts, PaneMenuIntent};

thread_local! {
    /// The tab strategies the pane under test arms into; every
    /// [`pane_with_rectangle`] opens them empty.
    static STRATEGIES: RefCell<crate::strategy_anchors::TabStrategies> = RefCell::default();
}

fn with_strategies<R>(body: impl FnOnce(&mut crate::strategy_anchors::TabStrategies) -> R) -> R {
    STRATEGIES.with_borrow_mut(body)
}

const SCREEN: egui::Rect = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(400.0, 700.0));

/// One frame of the layer menu, drawn the way the pane draws it; returns the
/// intents it answered with, unapplied.
fn menu_frame(
    pane: &mut ChartPane,
    ctx: &egui::Context,
    events: Vec<egui::Event>,
) -> Vec<PaneMenuIntent> {
    with_strategies(|strategies| menu_frame_over(pane, ctx, events, strategies))
}

fn menu_frame_over(
    pane: &mut ChartPane,
    ctx: &egui::Context,
    events: Vec<egui::Event>,
    strategies: &mut crate::strategy_anchors::TabStrategies,
) -> Vec<PaneMenuIntent> {
    with_chrome_over(Tool::Pointer, strategies, |chrome| {
        let mut intents = Vec::new();
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(SCREEN),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let strategies = chrome.strategies.pane(pane.id);
                    let (menu, model, view) = pane.menu_parts(
                        chrome.capabilities,
                        chrome.style,
                        strategies,
                        chrome.market,
                    );
                    let hosts = PaneMenuHosts {
                        paper: &mut *chrome.paper,
                    };
                    intents.extend(menu.draw_layer_menu(ui, &view, model, hosts));
                });
            },
        );
        intents
    })
}

/// Lay the menu out, then click the drawing-section entry named `label`.
fn click_entry(pane: &mut ChartPane, ctx: &egui::Context, label: &str) -> Vec<PaneMenuIntent> {
    let _ = menu_frame(pane, ctx, Vec::new());
    let pos = pane
        .context_menu
        .menu_rects
        .iter()
        .find(|(entry, _)| *entry == label)
        .unwrap_or_else(|| panic!("{label} is offered"))
        .1
        .center();
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::default(),
    };
    menu_frame(
        pane,
        ctx,
        vec![egui::Event::PointerMoved(pos), button(true), button(false)],
    )
}

fn tool(id: &str) -> drawings::DrawingTool {
    drawings::DRAWING_TOOLS
        .into_iter()
        .find(|tool| tool.id() == id)
        .unwrap_or_else(|| panic!("the {id} tool is registered"))
}

fn pane_with_rectangle() -> (ChartPane, DrawingId) {
    let rectangle = tool("rectangle");
    let mut pane = ChartPane::flow(1, BarSpec::Tick(50), "TESTUSDT".to_owned());
    pane.drawings.place(rectangle, ChartPoint::at(1.0, 100.0));
    pane.drawings.place(rectangle, ChartPoint::at(5.0, 110.0));
    pane.drawings.select(None);
    assert_eq!(pane.drawings.items().len(), 1);
    let id = pane.drawings.items()[0].id;
    with_strategies(|strategies| *strategies = Default::default());
    (pane, id)
}

fn apply(pane: &mut ChartPane, intents: Vec<PaneMenuIntent>) {
    with_strategies(|strategies| {
        with_chrome_over(Tool::Pointer, strategies, |chrome| {
            pane.apply_menu_intents(intents, chrome)
        })
    });
}

/// A strategy riding `drawing`, armed straight on the anchors.
fn arm_strategy(pane: &mut ChartPane, drawing: DrawingId) {
    let instance = crate::strategy_anchors::AnchoredInstance {
        drawing,
        preset: "BF".to_owned(),
        spec: quantick_strategy::presets::StoredPreset::starting_point(quantick_engine::Side::Sell),
        armed: quantick_strategy::ArmedStrategy::new(
            quantick_strategy::StrategyParams {
                side: quantick_engine::Side::Sell,
                quantity: rust_decimal::Decimal::ONE,
                tp_mult: rust_decimal::Decimal::ONE,
                sl_mult: rust_decimal::Decimal::ONE,
                rearm: quantick_strategy::Rearm::OneShot,
                on_break: quantick_strategy::BreakPolicy::Ignore,
                execution: quantick_strategy::Execution::Paper,
                bracket: None,
            },
            Box::new(quantick_strategy::ForceTrigger::new(
                quantick_strategy::ForceParams::default_band(),
            )),
        ),
        alarm: None,
        cue: crate::audio::Cue::default(),
        mark: crate::strategy_anchors::AlarmMark::Quiet,
    };
    with_strategies(|strategies| strategies.pane_mut(pane.id).anchors.arm(instance));
}

fn strategy_state(pane: &ChartPane, drawing: DrawingId) -> Option<quantick_strategy::ArmedState> {
    with_strategies(|strategies| {
        (strategies.anchors(pane.id))
            .and_then(|anchors| anchors.for_drawing(drawing))
            .map(|instance| instance.armed.state().clone())
    })
}

fn popup_request(pane: &ChartPane) -> Option<DrawingId> {
    with_strategies(|strategies| strategies.pane(pane.id)?.popup_request())
}

#[test]
fn the_drawing_section_intents_write_the_drawing() {
    let (mut pane, id) = pane_with_rectangle();
    apply(
        &mut pane,
        vec![
            PaneMenuIntent::SelectDrawing(id),
            PaneMenuIntent::RenameDrawing {
                id,
                name: "range high".to_owned(),
            },
            PaneMenuIntent::SetDrawingHidden { id, hidden: true },
            PaneMenuIntent::SetDrawingLocked { id, locked: true },
        ],
    );
    let drawing = &pane.drawings.items()[0];
    assert_eq!(pane.drawings.selected(), Some(0));
    assert_eq!(drawing.name.as_deref(), Some("range high"));
    assert!(drawing.hidden);
    assert!(drawing.locked);
}

#[test]
fn save_drawing_menu_click_and_readback_use_the_scoped_preference() {
    let (mut pane, _) = pane_with_rectangle();
    let key = quantick_stores::market_settings::DrawingKey::of_pane(
        "binance",
        "TESTUSDT".to_owned(),
        None,
    )
    .in_scope(quantick_workspace::market_settings::DrawingScope {
        workspace: 1,
        layout: quantick_workspace::layout_document::LayoutId(1),
    });
    pane.layout.drawings_key = Some(key.clone());
    let intents = click_entry(&mut pane, &egui::Context::default(), "Save drawing");
    assert!(
        intents
            .iter()
            .any(|intent| matches!(intent, PaneMenuIntent::SetDrawingAutosave(false)))
    );
    with_strategies(|strategies| {
        with_chrome_over(Tool::Pointer, strategies, |chrome| {
            pane.apply_menu_intents(intents, chrome);
            assert!(!chrome.market.drawing_autosave(&key));
            let (_, _, view) = pane.menu_parts(
                chrome.capabilities,
                chrome.style,
                chrome.strategies.pane(pane.id),
                chrome.market,
            );
            assert!(!view.drawing_autosave);
        })
    });
}

#[test]
fn delete_removes_an_unlocked_drawing_and_spares_a_locked_one() {
    let (mut pane, id) = pane_with_rectangle();
    arm_strategy(&mut pane, id);
    apply(
        &mut pane,
        vec![
            PaneMenuIntent::SetDrawingLocked { id, locked: true },
            PaneMenuIntent::DeleteDrawing(id),
        ],
    );
    assert_eq!(
        pane.drawings.items().len(),
        1,
        "a locked object never deletes by accident"
    );
    assert!(strategy_state(&pane, id).is_some());

    apply(
        &mut pane,
        vec![
            PaneMenuIntent::SetDrawingLocked { id, locked: false },
            PaneMenuIntent::DeleteDrawing(id),
        ],
    );
    assert!(pane.drawings.items().is_empty());
    assert!(
        strategy_state(&pane, id).is_none(),
        "the strategy dies with its drawing"
    );
}

#[test]
fn intents_for_a_drawing_that_is_gone_do_nothing() {
    let (mut pane, id) = pane_with_rectangle();
    apply(&mut pane, vec![PaneMenuIntent::DeleteDrawing(id)]);
    assert!(pane.drawings.items().is_empty());
    // Every drawing intent at the stale id: no panic, nothing written.
    apply(
        &mut pane,
        vec![
            PaneMenuIntent::SelectDrawing(id),
            PaneMenuIntent::RenameDrawing {
                id,
                name: "ghost".to_owned(),
            },
            PaneMenuIntent::SetDrawingLocked { id, locked: true },
            PaneMenuIntent::SetDrawingHidden { id, hidden: true },
            PaneMenuIntent::DeleteDrawing(id),
            PaneMenuIntent::StrategyAdd(id),
            PaneMenuIntent::StrategyDisarm(id),
            PaneMenuIntent::StrategyRearm(id),
            PaneMenuIntent::StrategyRemove(id),
        ],
    );
    assert!(pane.drawings.items().is_empty());
    assert_eq!(pane.drawings.selected(), None);
    assert_eq!(popup_request(&pane), None);
}

#[test]
fn a_closing_menu_commits_the_rename_in_flight_and_only_a_changed_one() {
    let (mut pane, id) = pane_with_rectangle();

    pane.core.model.menu.drawing = Some(id);
    pane.core.model.menu.rename = "zone-1".to_owned();
    assert!(
        pane.context_menu
            .close(&mut pane.core.model, &pane.core.drawings)
            .is_empty(),
        "an untouched name asks for nothing"
    );
    assert!(
        pane.core.model.menu.drawing.is_none(),
        "closing lets go of the drawing"
    );

    pane.core.model.menu.drawing = Some(id);
    pane.core.model.menu.rename = "vwap anchor".to_owned();
    let commit = pane
        .context_menu
        .close(&mut pane.core.model, &pane.core.drawings);
    apply(&mut pane, commit.into_iter().collect());
    assert_eq!(
        pane.core.drawings.items()[0].name.as_deref(),
        Some("vwap anchor")
    );
}

#[test]
fn the_menus_delete_lets_go_of_the_drawing_and_its_half_typed_name() {
    let ctx = egui::Context::default();
    let (mut pane, id) = pane_with_rectangle();
    pane.model.menu.drawing = Some(id);
    pane.model.menu.rename = "half typed".to_owned();

    let intents = click_entry(&mut pane, &ctx, "Delete");
    assert!(matches!(
        intents.as_slice(),
        [PaneMenuIntent::DeleteDrawing(deleted)] if *deleted == id
    ));
    apply(&mut pane, intents);
    assert!(pane.drawings.items().is_empty());
    assert_eq!(pane.core.model.menu.drawing, None);
    assert!(pane.core.model.menu.rename.is_empty());
    assert!(
        pane.context_menu
            .close(&mut pane.core.model, &pane.core.drawings)
            .is_empty()
    );
}

#[test]
fn a_drawing_deleted_under_the_open_menu_drops_its_section_and_name() {
    let ctx = egui::Context::default();
    let (mut pane, id) = pane_with_rectangle();
    pane.model.menu.drawing = Some(id);
    pane.model.menu.rename = "half typed".to_owned();
    assert!(pane.drawings.remove_by_id(id));

    assert!(menu_frame(&mut pane, &ctx, Vec::new()).is_empty());
    assert_eq!(pane.model.menu.drawing, None);
    assert!(pane.model.menu.rename.is_empty());
    let left: Vec<_> = pane
        .context_menu
        .menu_rects
        .iter()
        .map(|(label, _)| *label)
        .collect();
    assert_eq!(
        left,
        [
            "configure footprint",
            "configure L2",
            "configure bubbles",
            "Save drawing"
        ],
        "no section for a ghost, only the chart's settings doors"
    );
}

#[test]
fn the_strategy_seat_answers_each_click_with_its_intent() {
    let ctx = egui::Context::default();
    let (mut pane, id) = pane_with_rectangle();
    pane.model.menu.drawing = Some(id);
    arm_strategy(&mut pane, id);

    let disarm = click_entry(&mut pane, &ctx, "Disarm");
    assert!(matches!(
        disarm.as_slice(),
        [PaneMenuIntent::StrategyDisarm(drawing)] if *drawing == id
    ));
    apply(&mut pane, disarm);

    let rearm = click_entry(&mut pane, &ctx, "Re-arm");
    assert!(matches!(
        rearm.as_slice(),
        [PaneMenuIntent::StrategyRearm(drawing)] if *drawing == id
    ));

    let remove = click_entry(&mut pane, &ctx, "Remove strategy");
    assert!(matches!(
        remove.as_slice(),
        [PaneMenuIntent::StrategyRemove(drawing)] if *drawing == id
    ));
}

#[test]
fn strategy_intents_leave_an_unswept_strategy_alone_once_its_drawing_is_gone() {
    use quantick_strategy::ArmedState;
    let (mut pane, id) = pane_with_rectangle();
    arm_strategy(&mut pane, id);
    // Removed without the orphan sweep: the instance is still on the anchors.
    assert!(pane.drawings.remove_by_id(id));

    apply(
        &mut pane,
        vec![
            PaneMenuIntent::StrategyDisarm(id),
            PaneMenuIntent::StrategyRearm(id),
            PaneMenuIntent::StrategyRemove(id),
        ],
    );
    assert!(matches!(strategy_state(&pane, id), Some(ArmedState::Armed)));
}

#[test]
fn an_unchanged_rename_blur_records_nothing() {
    let ctx = egui::Context::default();
    let (mut pane, id) = pane_with_rectangle();
    pane.model.menu.drawing = Some(id);
    pane.model.menu.rename = "zone-1".to_owned();
    // Focus the field, then click away from it: the blur of an untouched
    // name asks for no rename, so no undo step is recorded.
    let _ = click_entry(&mut pane, &ctx, "Rename");
    let away = egui::pos2(390.0, 690.0);
    let button = |pressed| egui::Event::PointerButton {
        pos: away,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::default(),
    };
    let blur = menu_frame(
        &mut pane,
        &ctx,
        vec![egui::Event::PointerMoved(away), button(true), button(false)],
    );
    assert!(
        !blur
            .iter()
            .any(|intent| matches!(intent, PaneMenuIntent::RenameDrawing { .. })),
        "an unchanged blur asks for no rename"
    );

    // The control: the same focus-and-blur with a changed name does rename,
    // so the silence above is the guard's, not a blur that never happened.
    pane.model.menu.rename = "new name".to_owned();
    let _ = click_entry(&mut pane, &ctx, "Rename");
    let blur = menu_frame(
        &mut pane,
        &ctx,
        vec![egui::Event::PointerMoved(away), button(true), button(false)],
    );
    assert!(
        blur.iter()
            .any(|intent| matches!(intent, PaneMenuIntent::RenameDrawing { name, .. } if name == "new name")),
        "a changed blur renames"
    );
}

#[test]
fn a_layer_intent_is_the_layer_setter() {
    let mut pane = ChartPane::flow(1, BarSpec::Tick(50), "TESTUSDT".to_owned());
    let style = crate::style::ChartStyle::default();
    let layer = ChartLayer::PointerPrice;
    let before = pane.layer_visible(layer, &style);
    apply(
        &mut pane,
        vec![PaneMenuIntent::SetLayerVisible {
            layer,
            visible: !before,
        }],
    );
    assert_eq!(pane.layer_visible(layer, &style), !before);
}

#[test]
fn the_tape_intents_write_the_lanes_own_fields() {
    let mut pane = ChartPane::flow(1, BarSpec::Tick(50), "TESTUSDT".to_owned());
    let window = LaneWindow::Fixed { ms: 60_000 };
    let ignore = !pane
        .orderflow
        .as_ref()
        .expect("a flow pane has a tape")
        .ignore_flow_opening();
    apply(
        &mut pane,
        vec![
            PaneMenuIntent::SetLaneWindow(window),
            PaneMenuIntent::SetIgnoreFlowOpening(ignore),
        ],
    );
    let orderflow = pane.orderflow.as_ref().expect("still a flow pane");
    assert_eq!(orderflow.live_lane_window(), window);
    assert_eq!(orderflow.ignore_flow_opening(), ignore);
}

#[test]
fn a_place_arms_the_pointer_and_opens_the_caret_as_before() {
    let mut pane = pane_of_prints(20, 1);
    with_chrome(Tool::Crosshair, |chrome| {
        pane.apply_menu_intent(
            PaneMenuIntent::Place {
                tool: tool("text").id(),
                point: ChartPoint::at(3.0, 100.0),
            },
            chrome,
        );
        assert_eq!(chrome.toolrail.tool(), Tool::Pointer, "one-shot placing");
        assert!(*chrome.begin_text_edit, "a text object wants the caret");
    });
    assert_eq!(pane.drawings.items().len(), 1);
}

#[test]
fn chrome_intents_ask_the_window() {
    use quantick_chart_interaction::pane_ask::PaneAsk;
    let mut pane = pane_with_indicator("rsi", vec![vec![1.0, 2.0]]);
    let slot = pane.indicators.all()[0].slot;
    with_chrome(Tool::Pointer, |chrome| {
        pane.apply_menu_intent(PaneMenuIntent::OpenFootprintSettings, chrome);
        pane.apply_menu_intent(PaneMenuIntent::ToggleIndicatorHidden(slot.0), chrome);
        assert!(
            !pane.indicators.all()[0].hidden,
            "the window applies the hide"
        );
        assert_eq!(
            pane.model.take_asks(),
            [PaneAsk::FootprintSettings, PaneAsk::HideIndicator(slot.0)],
            "asked of the window"
        );

        pane.apply_menu_intent(
            PaneMenuIntent::ObjectsAsk(quantick_chart_interaction::pane::ObjectAction::DeleteAll),
            chrome,
        );
        assert_eq!(
            chrome.drawing_chrome.menu_target(),
            Some(pane.id),
            "the ask is tagged with the pane the menu belongs to"
        );
    });
}

#[test]
fn strategy_intents_drive_the_instance_on_the_drawing() {
    use quantick_strategy::ArmedState;
    let (mut pane, id) = pane_with_rectangle();

    apply(&mut pane, vec![PaneMenuIntent::StrategyAdd(id)]);
    assert_eq!(popup_request(&pane), Some(id));

    arm_strategy(&mut pane, id);
    apply(&mut pane, vec![PaneMenuIntent::StrategyDisarm(id)]);
    assert!(matches!(
        strategy_state(&pane, id),
        Some(ArmedState::Disarmed { .. })
    ));

    apply(&mut pane, vec![PaneMenuIntent::StrategyRearm(id)]);
    assert!(matches!(strategy_state(&pane, id), Some(ArmedState::Armed)));

    apply(&mut pane, vec![PaneMenuIntent::StrategyRemove(id)]);
    assert!(strategy_state(&pane, id).is_none());
}

#[test]
fn shared_model_selection_tracks_copy_reorder_remove_and_undo_by_identity() {
    let (mut pane, original) = pane_with_rectangle();
    apply(&mut pane, vec![PaneMenuIntent::SelectDrawing(original)]);
    assert_eq!(pane.model.selection.get(), Some(original));
    let copy = pane.drawings.duplicate_selected(2.0).expect("copy").copy;
    assert_ne!(copy, original);
    assert_eq!(pane.model.selection.get(), Some(copy));
    pane.drawings.bring_to_front(0);
    assert_eq!(pane.model.selection.get(), Some(copy));
    assert_eq!(pane.drawings.selected_id(), Some(copy));
    assert_eq!(pane.drawings.selected(), pane.drawings.index_of(copy));
    assert!(pane.drawings.remove_by_id(copy));
    assert_eq!(pane.model.selection.get(), None);
    assert!(pane.drawings.undo());
    assert!(pane.drawings.index_of(copy).is_some());
    assert_eq!(
        pane.model.selection.get(),
        None,
        "undo restores objects, not a discarded selection"
    );
    apply(&mut pane, vec![PaneMenuIntent::SelectDrawing(copy)]);
    assert!(pane.drawings.undo()); // undo reorder: the surviving identity stays selected
    assert_eq!(pane.model.selection.get(), Some(copy));
    assert_eq!(pane.drawings.selected(), pane.drawings.index_of(copy));
    assert!(pane.drawings.undo()); // undo duplicate: the selected identity leaves
    assert_eq!(pane.model.selection.get(), None);
    assert!(pane.drawings.index_of(original).is_some());
    assert!(pane.drawings.redo());
    assert_eq!(pane.model.selection.get(), None);
}

fn pointer_events(pos: egui::Pos2, pressed: bool) -> Vec<egui::Event> {
    vec![
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::default(),
        },
    ]
}
fn traced(pane: &ChartPane, label: &str) -> egui::Pos2 {
    pane.context_menu
        .menu_rects
        .iter()
        .find(|(name, _)| *name == label)
        .unwrap_or_else(|| panic!("{label} is painted"))
        .1
        .center()
}
#[test]
fn native_tape_menu_real_widgets_emit_layer_preset_and_custom_duration_intents() {
    let ctx = egui::Context::default();
    let mut pane = ChartPane::flow(1, BarSpec::Tick(50), "TESTUSDT".into());
    pane.orderflow.as_mut().unwrap().edit_config(|config| {
        config.live_lane.native_tape = true;
        config.live_lane.show_aggressions = true;
        config.volume_dots.enabled = true;
    });
    assert!(
        pane.orderflow
            .as_ref()
            .unwrap()
            .cached_config()
            .native_tape()
    );
    let _ = quantick_chart_interaction::pane::update(
        &mut pane.model,
        quantick_chart_interaction::pane::Intent::OpenMenu(
            quantick_chart_interaction::pane::ContextPress {
                price: 123.0,
                on_tape: true,
                drawing: None,
                places: vec![],
            },
        ),
    );
    pane.frame.lane_reference_ms = Some(20_000);
    pane.orderflow
        .as_mut()
        .unwrap()
        .set_live_lane_window(LaneWindow::Fixed { ms: 60_000 });
    let _ = menu_frame(&mut pane, &ctx, vec![]);
    let layer = ChartLayer::TapeChart;
    let pos = pane
        .context_menu
        .layer_menu_rects
        .iter()
        .find(|(l, _)| *l == layer)
        .expect("tape switch")
        .1
        .center();
    let _ = menu_frame(&mut pane, &ctx, pointer_events(pos, true));
    let intents = menu_frame(&mut pane, &ctx, pointer_events(pos, false));
    assert!(intents.iter().any(
        |i| matches!(i, PaneMenuIntent::SetLayerVisible { layer: l, visible: false } if *l == layer)
    ));
    // Keep the tape present while exercising its window controls.
    let _ = click_entry(&mut pane, &ctx, "Tape window menu");
    let _ = menu_frame(&mut pane, &ctx, vec![]);
    let preset = traced(&pane, "Tape window"); // first option follows the bars
    let _ = menu_frame(&mut pane, &ctx, pointer_events(preset, true));
    let intents = menu_frame(&mut pane, &ctx, pointer_events(preset, false));
    assert_eq!(
        intents,
        vec![PaneMenuIntent::SetLaneWindow(LaneWindow::default())]
    );
    apply(&mut pane, intents);
    assert_eq!(
        pane.orderflow.as_ref().unwrap().live_lane_window(),
        LaneWindow::default()
    );
    let _ = click_entry(&mut pane, &ctx, "Tape window menu");
    let _ = menu_frame(&mut pane, &ctx, vec![]);
    let preset = pane
        .context_menu
        .menu_rects
        .iter()
        .filter(|(label, _)| *label == "Tape window")
        .nth(1)
        .expect("10 s preset")
        .1
        .center();
    let _ = menu_frame(&mut pane, &ctx, pointer_events(preset, true));
    let intents = menu_frame(&mut pane, &ctx, pointer_events(preset, false));
    assert_eq!(
        intents,
        vec![PaneMenuIntent::SetLaneWindow(LaneWindow::Fixed {
            ms: 10_000
        })]
    );
    apply(&mut pane, intents);
    let _ = click_entry(&mut pane, &ctx, "Tape window menu");
    let _ = menu_frame(&mut pane, &ctx, vec![]);
    let custom = traced(&pane, "Custom duration");
    let _ = menu_frame(&mut pane, &ctx, pointer_events(custom, true));
    let intents = menu_frame(
        &mut pane,
        &ctx,
        vec![egui::Event::PointerMoved(custom + egui::vec2(7.0, 0.0))],
    );
    assert!(
        matches!(intents.as_slice(), [PaneMenuIntent::SetLaneWindow(LaneWindow::Fixed { ms })] if *ms > 15_000)
    );
    apply(&mut pane, intents);
    let _ = menu_frame(
        &mut pane,
        &ctx,
        pointer_events(custom + egui::vec2(7.0, 0.0), false),
    );
    assert!(
        matches!(pane.orderflow.as_ref().unwrap().live_lane_window(), LaneWindow::Fixed { ms } if ms > 15_000)
    );
}
