//! Real frame adapters over one retained runtime, including hidden-root intake.
use super::*;
use crate::panel_test_support::TestPass as _;
use quantick_workspace::arrangement::{
    TabId,
    windows::{TransferTarget, WindowId},
};

pub(super) fn viewport_input(
    id: WindowId,
    scale: f32,
    origin: egui::Pos2,
    events: Vec<egui::Event>,
) -> egui::RawInput {
    let viewport = super::super::native_windows::viewport(id);
    let mut input = egui::RawInput {
        viewport_id: viewport,
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, TEST_WINDOW)),
        events,
        ..Default::default()
    };
    let info = input.viewports.entry(viewport).or_default();
    info.native_pixels_per_point = Some(scale);
    info.inner_rect = Some(egui::Rect::from_min_size(origin, TEST_WINDOW));
    input
}

fn paint_window(
    app: &mut QuantickApp,
    ctx: &egui::Context,
    id: WindowId,
    scale: f32,
    origin: egui::Pos2,
) {
    paint_window_with(app, ctx, id, viewport_input(id, scale, origin, vec![]));
}

fn paint_window_with(
    app: &mut QuantickApp,
    ctx: &egui::Context,
    id: WindowId,
    input: egui::RawInput,
) {
    let now = frame_instant(ctx);
    let _ = ctx.test_pass(input, |ctx| {
        ctx.root_ui(|ui| super::super::native_windows::paint(app, ui, id, now))
    });
}

#[derive(Default)]
struct NativeViewportOutputReplay {
    windows: egui::ViewportIdMap<ReplayedNativeViewport>,
}

struct ReplayedNativeViewport {
    builder: egui::ViewportBuilder,
    deferred: Vec<egui::ViewportCommand>,
    visible: bool,
    visibility: Vec<bool>,
    placements: usize,
}

impl NativeViewportOutputReplay {
    fn update(&mut self, id: egui::ViewportId, builder: egui::ViewportBuilder) {
        use std::collections::hash_map::Entry;
        match self.windows.entry(id) {
            Entry::Vacant(entry) => {
                entry.insert(ReplayedNativeViewport {
                    visible: builder.visible.unwrap_or(true),
                    builder,
                    deferred: Vec::new(),
                    visibility: Vec::new(),
                    placements: 0,
                });
            }
            Entry::Occupied(mut entry) => {
                let window = entry.get_mut();
                let (commands, recreate) = window.builder.patch(builder);
                assert!(!recreate, "tab transfers retain their native windows");
                window.deferred.extend(commands);
            }
        }
    }

    fn output(&mut self, output: egui::OrderedViewportIdMap<egui::ViewportOutput>) {
        // Match eframe 0.29's handle_viewport_output: patch every builder,
        // then apply its deferred patch commands before explicit commands.
        for (id, output) in output {
            self.update(id, output.builder);
            let window = self.windows.get_mut(&id).unwrap();
            window.deferred.extend(output.commands);
            for command in window.deferred.drain(..) {
                match command {
                    egui::ViewportCommand::Visible(visible) => {
                        window.visible = visible;
                        window.visibility.push(visible);
                    }
                    egui::ViewportCommand::OuterPosition(_) => window.placements += 1,
                    _ => {}
                }
            }
        }
    }
}

#[test]
fn market_windows_positioned_children_recover_visibility_after_repeated_backend_output() {
    use std::{cell::RefCell, rc::Rc};
    let ctx = egui::Context::default();
    pin_frame_clock(&ctx);
    let (mut app, _, _, _) = test_app();
    let _second = open_second_tab(&mut app, &ctx, "ETHUSDT");
    let identities = |app: &QuantickApp| {
        app.runtime
            .tabs
            .iter_with_ids()
            .map(|(id, tab)| {
                (
                    id,
                    std::ptr::from_ref(tab),
                    tab.flow_pane.indicator_worker.progress().instance,
                )
            })
            .collect::<Vec<_>>()
    };
    let before = identities(&app);
    let first = TabId(app.runtime.tabs.id_at(0));
    let second = TabId(app.runtime.tabs.id_at(1));
    let replay = Rc::new(RefCell::new(NativeViewportOutputReplay::default()));
    let renderer = Rc::clone(&replay);
    ctx.set_embed_viewports(false);
    egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
        renderer
            .borrow_mut()
            .update(viewport.ids.this, viewport.builder);
        let mut input = viewport_input(WindowId::ROOT, 1.5, egui::Pos2::ZERO, vec![]);
        input.viewport_id = viewport.ids.this;
        let info = input.viewports.entry(viewport.ids.this).or_default();
        info.native_pixels_per_point = Some(1.5);
        info.inner_rect = input.screen_rect;
        let output = ctx.test_pass(input, |ctx| ctx.root_ui(|ui| (viewport.viewport_ui_cb)(ui)));
        renderer.borrow_mut().output(output.viewport_output);
    });
    let frame = |app: &mut QuantickApp| {
        let now = frame_instant(&ctx);
        let output = ctx.test_pass(
            viewport_input(WindowId::ROOT, 1.5, egui::Pos2::ZERO, vec![]),
            |ctx| ctx.root_ui(|ui| app.draw_frame(ui, now)),
        );
        replay.borrow_mut().output(output.viewport_output);
    };
    let detach = |app: &mut QuantickApp, tab| {
        let child = app
            .runtime
            .tabs
            .transfer_tab(tab, TransferTarget::NewWindow, 0)
            .unwrap()
            .destination;
        app.presentation.native.request_position(
            child,
            quantick_workspace::arrangement::tab_drag::Point { x: 420.0, y: 360.0 },
        );
        child
    };
    let assert_visible = |app: &QuantickApp| {
        let replay = replay.borrow();
        for window in app.runtime.tabs.windows().windows() {
            let id = super::super::native_windows::viewport(window.id);
            let native = &replay.windows[&id];
            assert!(native.visible, "live child {:?} remains hidden", window.id);
            assert_eq!(native.placements, 1, "placement must not pin later moves");
        }
    };

    let child = detach(&mut app, second);
    frame(&mut app);
    let child_viewport = super::super::native_windows::viewport(child);
    assert!(replay.borrow().windows[&child_viewport].visible);
    frame(&mut app);
    assert!(replay.borrow().windows[&child_viewport].visible);
    app.runtime.tabs.close_window(WindowId::ROOT).unwrap();
    let sibling = detach(&mut app, first);
    for _ in 0..3 {
        let source = app.runtime.tabs.windows().owner(second).unwrap();
        let destination = detach(&mut app, second);
        assert_ne!(source, destination);
        assert!(app.runtime.tabs.windows().window(source).is_none());
        assert!(app.runtime.tabs.windows().window(WindowId::ROOT).is_none());
        assert!(app.runtime.tabs.windows().window(sibling).is_some());
        frame(&mut app);
        frame(&mut app);
        assert_visible(&app);
        assert_eq!(identities(&app), before);
    }
    // egui 0.29's `ViewportBuilder::patch` compared `visible` with `active`,
    // so a sibling's stale hidden builder re-hid a shown child; 0.38 compares
    // it with `visible` and sends no such command.
    assert!(
        replay.borrow().windows.values().all(|window| {
            !window
                .visibility
                .windows(2)
                .any(|pair| pair == [true, false])
        }),
        "no stale hidden builder re-hides a shown child"
    );
    ctx.set_embed_viewports(true);
    egui::Context::set_immediate_viewport_renderer(|_, _| {
        panic!("unexpected immediate renderer after test cleanup");
    });
}

#[test]
fn market_windows_native_paint_never_drains_or_reconstructs_runtime_owners() {
    let ctx = egui::Context::default();
    pin_frame_clock(&ctx);
    let (mut app, first, _, _) = test_app();
    let second = open_second_tab(&mut app, &ctx, "ETHUSDT");
    let identities = |app: &QuantickApp| {
        app.runtime
            .tabs
            .iter_with_ids()
            .map(|(id, tab)| {
                (
                    id,
                    std::ptr::from_ref(tab),
                    tab.flow_pane.indicator_worker.progress().instance,
                    tab.core.session.snapshot(),
                )
            })
            .collect::<Vec<_>>()
    };
    let before = identities(&app);
    let second_id = TabId(app.runtime.tabs.id_at(1));
    let child = app
        .runtime
        .tabs
        .transfer_tab(second_id, TransferTarget::NewWindow, 0)
        .unwrap()
        .destination;
    assert_eq!(identities(&app), before);
    for source in [&first, &second.events] {
        source.try_send(FeedEvent::Live(trade(1))).unwrap();
    }
    let now = frame_instant(&ctx);
    let _ = ctx.test_pass(
        viewport_input(WindowId::ROOT, 1.5, egui::pos2(0.0, 0.0), vec![]),
        |ctx| super::super::frame::process(&mut app, ctx, now),
    );
    assert!(app.runtime.tabs.iter().all(|tab| tab.link.live_trades == 1));
    for source in [&first, &second.events] {
        source.try_send(FeedEvent::Live(trade(2))).unwrap();
    }
    let intake_frame = app.health.frames.last_frame();
    paint_window(&mut app, &ctx, WindowId::ROOT, 1.5, egui::pos2(0.0, 0.0));
    paint_window(&mut app, &ctx, child, 1.0, egui::pos2(-1920.0, 104.0));
    assert_eq!(
        app.health.frames.last_frame(),
        intake_frame,
        "view painting cannot become a process tick"
    );
    assert!(
        app.runtime.tabs.iter().all(|tab| tab.link.live_trades == 1),
        "both view paints leave intake to the one process stage"
    );
    let now = frame_instant(&ctx);
    let _ = ctx.test_pass(
        viewport_input(WindowId::ROOT, 1.5, egui::Pos2::ZERO, vec![]),
        |ctx| super::super::frame::process(&mut app, ctx, now),
    );
    assert!(app.runtime.tabs.iter().all(|tab| tab.link.live_trades == 2));
    assert_eq!(
        app.runtime
            .tabs
            .windows()
            .window(WindowId::ROOT)
            .unwrap()
            .selected(),
        TabId(app.runtime.tabs.id_at(0))
    );
    assert_eq!(
        app.runtime.tabs.windows().window(child).unwrap().selected(),
        second_id
    );
    app.runtime.tabs.close_window(WindowId::ROOT).unwrap();
    assert!(app.runtime.tabs.windows().window(WindowId::ROOT).is_none());
    first.try_send(FeedEvent::Live(trade(3))).unwrap();
    let now = frame_instant(&ctx);
    let _ = ctx.test_pass(
        viewport_input(WindowId::ROOT, 1.5, egui::Pos2::ZERO, vec![]),
        |ctx| super::super::frame::process(&mut app, ctx, now),
    );
    assert_eq!(
        app.runtime.tabs[0].link.live_trades, 3,
        "a hidden native root still services every retained feed"
    );
    let after = identities(&app);
    assert_eq!(
        before
            .iter()
            .map(|entry| (&entry.0, &entry.1, &entry.2))
            .collect::<Vec<_>>(),
        after
            .iter()
            .map(|entry| (&entry.0, &entry.1, &entry.2))
            .collect::<Vec<_>>()
    );
}

#[test]
fn market_windows_capture_all_native_strips_in_visible_order_with_matching_selected_index() {
    let ctx = egui::Context::default();
    let (mut app, _, _, _) = test_app();
    app.config.feeds[0].symbols.push("BTCUSDT".to_owned());
    let _second = open_second_tab(&mut app, &ctx, "ETHUSDT");
    let _third = open_second_tab(&mut app, &ctx, "BTCUSDT");
    let ids: Vec<_> = app
        .runtime
        .tabs
        .iter_with_ids()
        .map(|(id, _)| TabId(id))
        .collect();
    app.runtime
        .tabs
        .transfer_tab(ids[2], TransferTarget::Window(WindowId::ROOT), 0)
        .unwrap();
    let child = app
        .runtime
        .tabs
        .transfer_tab(ids[0], TransferTarget::NewWindow, 0)
        .unwrap()
        .destination;
    app.runtime.tabs.focus_window(child).unwrap();
    app.runtime.tabs.present_window(child).unwrap();
    let saved = app.workspace_state().capture_workspace();
    assert_eq!(
        saved
            .tabs
            .iter()
            .map(|tab| tab.symbol.as_str())
            .collect::<Vec<_>>(),
        ["BTCUSDT", "ETHUSDT", "TESTUSDT"]
    );
    assert_eq!(saved.active_tab, 2);
    let roundtrip: Workspace = toml::from_str(&toml::to_string(&saved).unwrap()).unwrap();
    assert_eq!(roundtrip.tabs.len(), 3);
    assert_eq!(roundtrip.active_tab, 2);
    let restored = ui_state::restore(roundtrip, &app.config, crate::pane::clamp_pane_fraction);
    assert_eq!(restored.tabs, saved.tabs);
}

#[test]
fn market_windows_actual_pointer_reorder_is_atomic_and_escape_wins_release() {
    let ctx = egui::Context::default();
    let (mut app, _, _, _) = test_app();
    app.config.feeds[0].symbols.push("BTCUSDT".to_owned());
    let _second = open_second_tab(&mut app, &ctx, "ETHUSDT");
    let _third = open_second_tab(&mut app, &ctx, "BTCUSDT");
    let frame = |app: &mut QuantickApp, events| {
        let now = frame_instant(&ctx);
        ctx.test_pass(
            viewport_input(WindowId::ROOT, 1.0, egui::Pos2::ZERO, events),
            |ctx| ctx.root_ui(|ui| app.draw_frame(ui, now)),
        )
    };
    for _ in 0..3 {
        frame(&mut app, vec![]);
    }
    let ids: Vec<_> = app
        .runtime
        .tabs
        .iter_with_ids()
        .map(|(id, _)| TabId(id))
        .collect();
    let first = app
        .chrome
        .title_bar
        .strip
        .tabs
        .iter()
        .find(|(index, _)| *index == 0)
        .unwrap()
        .1
        .center();
    let third = app
        .chrome
        .title_bar
        .strip
        .tabs
        .iter()
        .find(|(index, _)| *index == 2)
        .unwrap()
        .1;
    let target = egui::pos2(third.right() - 4.0, third.center().y);
    let button = |pos, pressed| pointer_button(pos, pressed);
    frame(
        &mut app,
        vec![egui::Event::PointerMoved(first), button(first, true)],
    );
    let moving = frame(&mut app, vec![egui::Event::PointerMoved(target)]);
    assert!(app.presentation.native.gesture.active().is_some());
    assert_eq!(
        app.runtime
            .tabs
            .windows()
            .window(WindowId::ROOT)
            .unwrap()
            .tabs(),
        ids
    );
    assert!(moving.shapes.iter().any(|shape| matches!(&shape.shape,egui::Shape::LineSegment { stroke,.. } if stroke.color == crate::theme::AMBER && stroke.width == 3.0_f32)),"the actual drag paints its insertion position");
    frame(&mut app, vec![button(target, false)]);
    assert_eq!(
        app.runtime
            .tabs
            .windows()
            .window(WindowId::ROOT)
            .unwrap()
            .tabs(),
        [ids[1], ids[2], ids[0]]
    );
    let before = app.runtime.tabs.windows().clone();
    let chip = app.chrome.title_bar.strip.tabs[0].1.center();
    frame(
        &mut app,
        vec![egui::Event::PointerMoved(chip), button(chip, true)],
    );
    let outside = egui::pos2(chip.x, 150.0);
    frame(&mut app, vec![egui::Event::PointerMoved(outside)]);
    frame(
        &mut app,
        vec![
            crate::event_test_support::key_press(egui::Key::Escape),
            button(outside, false),
        ],
    );
    assert_eq!(app.runtime.tabs.windows(), &before);
    assert!(app.presentation.native.gesture.active().is_none());
}

#[test]
fn market_windows_last_tab_detach_and_native_root_close_preserve_siblings() {
    let ctx = egui::Context::default();
    let (mut app, _, _, _) = test_app();
    let _second = open_second_tab(&mut app, &ctx, "ETHUSDT");
    let second = TabId(app.runtime.tabs.id_at(1));
    let child = app
        .runtime
        .tabs
        .transfer_tab(second, TransferTarget::NewWindow, 0)
        .unwrap()
        .destination;
    let mut input = viewport_input(WindowId::ROOT, 1.5, egui::Pos2::ZERO, vec![]);
    input
        .viewports
        .get_mut(&egui::ViewportId::ROOT)
        .unwrap()
        .events
        .push(egui::ViewportEvent::Close);
    let now = frame_instant(&ctx);
    let output = ctx.test_pass(input, |ctx| {
        super::super::native_windows::tick(&mut app, ctx, now)
    });
    let commands = &output.viewport_output[&egui::ViewportId::ROOT].commands;
    assert!(commands.contains(&egui::ViewportCommand::CancelClose));
    assert!(commands.contains(&egui::ViewportCommand::Visible(false)));
    assert_eq!(app.runtime.tabs.len(), 2);
    assert_eq!(app.runtime.tabs.windows().windows().len(), 1);
    assert_eq!(app.runtime.tabs.windows().windows()[0].id, child);
    let moved = app
        .runtime
        .tabs
        .transfer_tab(second, TransferTarget::NewWindow, 0)
        .unwrap();
    assert_ne!(moved.destination, child);
    assert_eq!(app.runtime.tabs.len(), 2);
}

#[test]
fn market_windows_final_child_close_exits_its_hidden_root_shell() {
    let ctx = egui::Context::default();
    let (mut app, _, _, _) = test_app();
    let tab = TabId(app.runtime.tabs.active_id());
    let child = app
        .runtime
        .tabs
        .transfer_tab(tab, TransferTarget::NewWindow, 0)
        .unwrap()
        .destination;
    assert!(
        app.runtime.tabs.windows().window(WindowId::ROOT).is_none(),
        "the last root tab may detach"
    );
    let mut input = viewport_input(child, 1.0, egui::pos2(-1920.0, 104.0), vec![]);
    input
        .viewports
        .get_mut(&super::super::native_windows::viewport(child))
        .unwrap()
        .events
        .push(egui::ViewportEvent::Close);
    let now = frame_instant(&ctx);
    let output = ctx.test_pass(input, |ctx| {
        ctx.root_ui(|ui| super::super::native_windows::paint(&mut app, ui, child, now))
    });
    assert!(
        output.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .contains(&egui::ViewportCommand::Close)
    );
    let mut input = viewport_input(WindowId::ROOT, 1.5, egui::Pos2::ZERO, vec![]);
    input
        .viewports
        .get_mut(&egui::ViewportId::ROOT)
        .unwrap()
        .events
        .push(egui::ViewportEvent::Close);
    let now = frame_instant(&ctx);
    let output = ctx.test_pass(input, |ctx| ctx.root_ui(|ui| app.draw_frame(ui, now)));
    assert!(
        !output.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .contains(&egui::ViewportCommand::CancelClose)
    );
    assert_eq!(
        app.runtime.tabs.len(),
        1,
        "exit keeps the tab available for final workspace save"
    );
}

#[test]
fn market_windows_physical_placement_uses_child_scale_after_a_higher_dpi_source() {
    let ctx = egui::Context::default();
    let (mut app, _, _, _) = test_app();
    let _second = open_second_tab(&mut app, &ctx, "ETHUSDT");
    paint_window(&mut app, &ctx, WindowId::ROOT, 1.5, egui::Pos2::ZERO);
    let tab = TabId(app.runtime.tabs.id_at(1));
    let child = app
        .runtime
        .tabs
        .transfer_tab(tab, TransferTarget::NewWindow, 0)
        .unwrap()
        .destination;
    app.presentation.native.request_position(
        child,
        quantick_workspace::arrangement::tab_drag::Point {
            x: -1800.0,
            y: 180.0,
        },
    );
    let now = frame_instant(&ctx);
    let output = ctx.test_pass(
        viewport_input(child, 1.0, egui::pos2(-1920.0, 104.0), vec![]),
        |ctx| ctx.root_ui(|ui| super::super::native_windows::paint(&mut app, ui, child, now)),
    );
    let commands = &output.viewport_output[&super::super::native_windows::viewport(child)].commands;
    assert!(
        commands.contains(&egui::ViewportCommand::OuterPosition(egui::pos2(
            -1800.0, 180.0
        )))
    );
    assert!(commands.contains(&egui::ViewportCommand::Visible(true)));
    let now = frame_instant(&ctx);
    let next = ctx.test_pass(
        viewport_input(child, 1.0, egui::pos2(-1800.0, 180.0), vec![]),
        |ctx| ctx.root_ui(|ui| super::super::native_windows::paint(&mut app, ui, child, now)),
    );
    assert!(
        !next.viewport_output[&super::super::native_windows::viewport(child)]
            .commands
            .iter()
            .any(|command| matches!(command, egui::ViewportCommand::OuterPosition(_))),
        "one-time placement cannot pin a trader's independently moved window"
    );
}

#[test]
fn market_window_control_placement_reports_acceptance_separately_from_native_observation() {
    use quantick_control::wire::WireU64;
    use quantick_control_handlers::market_windows::{NativeWindowHost, PlacementInput};
    use quantick_control_wire::{
        native_window::{WindowInput, WindowState},
        workspace::PhysicalPlacement,
    };
    let ctx = egui::Context::default();
    let (mut app, _, _, _) = test_app();
    let _second = open_second_tab(&mut app, &ctx, "ETHUSDT");
    let child = app
        .runtime
        .tabs
        .transfer_tab(
            TabId(app.runtime.tabs.id_at(1)),
            TransferTarget::NewWindow,
            0,
        )
        .unwrap()
        .destination;
    let requested = PhysicalPlacement {
        x_px: -1700,
        y_px: 180,
        width_px: 900,
        height_px: 600,
    };
    let accepted = app
        .place_native_window(PlacementInput {
            window_id: Some(WireU64::new(child.0)),
            placement: requested,
        })
        .unwrap();
    assert_eq!(accepted.requested, requested);
    assert!(
        app.market_windows().windows[1].observed.is_none(),
        "request acceptance must not fabricate OS observation"
    );
    app.request_targeted_native_window(WindowInput {
        window_id: Some(WireU64::new(child.0)),
        state: WindowState::Maximized,
    })
    .unwrap();
    let now = frame_instant(&ctx);
    let output = ctx.test_pass(
        viewport_input(child, 1.5, egui::pos2(-1200.0, 104.0), vec![]),
        |ctx| ctx.root_ui(|ui| super::super::native_windows::paint(&mut app, ui, child, now)),
    );
    let commands = &output.viewport_output[&super::super::native_windows::viewport(child)].commands;
    assert!(
        commands.contains(&egui::ViewportCommand::OuterPosition(egui::pos2(
            requested.x_px as f32 / 1.5,
            requested.y_px as f32 / 1.5
        )))
    );
    assert!(commands.contains(&egui::ViewportCommand::InnerSize(egui::vec2(600.0, 400.0))));
    assert!(commands.contains(&egui::ViewportCommand::Maximized(true)));
    let observed = app.market_windows().windows[1]
        .observed
        .as_ref()
        .unwrap()
        .inner
        .unwrap();
    assert_eq!(
        observed.x_px, -1800,
        "observed desktop position comes from viewport input, not the requested -1700"
    );
    assert_eq!(
        app.runtime
            .tabs
            .windows()
            .window(WindowId::ROOT)
            .unwrap()
            .tabs()
            .len(),
        1
    );
}

/// Two windows whose charts hold history: the root shows its first tab and
/// keeps another behind it, the child shows its own.
fn range_windows() -> (QuantickApp, egui::Context, WindowId, impl Sized) {
    let ctx = egui::Context::default();
    pin_frame_clock(&ctx);
    let (mut app, commands) = super::bare_canvas::bare_app_with_history(200);
    run_frame(&mut app, &ctx);
    let ends = ["ETHUSDT", "SOLUSDT"].map(|symbol| {
        let ends = open_second_tab(&mut app, &ctx, symbol);
        let trades = (1..=200).map(trade).collect();
        ends.events.try_send(FeedEvent::Backfilled(trades)).unwrap();
        run_frame(&mut app, &ctx);
        ends
    });
    let other = TabId(app.runtime.tabs.id_at(1));
    let moved = app
        .runtime
        .tabs
        .transfer_tab(other, TransferTarget::NewWindow, 0);
    app.runtime.tabs.focus_window(WindowId::ROOT).unwrap();
    app.runtime.tabs.present_window(WindowId::ROOT).unwrap();
    app.runtime.tabs.select(0);
    (app, ctx, moved.unwrap().destination, (commands, ends))
}

/// Each window paints its own tab every frame, and all of them share the one
/// range: painting the others must not clear the one under the hand.
#[test]
fn market_windows_keep_a_range_until_its_own_tab_leaves_the_front() {
    let (mut app, ctx, child, _ends) = range_windows();
    // Both windows once, then the root's facts back in reach of the helpers.
    let frame = |app: &mut QuantickApp, events| {
        let at = egui::Pos2::ZERO;
        let input = viewport_input(WindowId::ROOT, 1.0, at, events);
        paint_window_with(app, &ctx, WindowId::ROOT, input);
        paint_window(app, &ctx, child, 1.0, egui::pos2(-1920.0, 0.0));
        assert!(
            control_quick_range(app).is_none(),
            "the other window lists no action bar"
        );
        super::super::native_windows::present(app, WindowId::ROOT);
    };
    frame(&mut app, vec![]);
    let (_, start, end) = quick_range_ends(&app);
    let moved = egui::Event::PointerMoved;
    frame(&mut app, vec![moved(start), secondary_button(start, true)]);
    let held = |app: &QuantickApp| app.surfaces.drawing_chrome.quick_range_read().held();
    assert!(held(&app), "the press outlives the other window's paint");
    frame(&mut app, vec![moved(end)]);
    assert!(held(&app), "and so does the drag");
    frame(&mut app, vec![moved(end), secondary_button(end, false)]);
    let escape = vec![key_press(egui::Key::Escape)];
    let elsewhere = viewport_input(child, 1.0, egui::Pos2::ZERO, escape);
    paint_window_with(&mut app, &ctx, child, elsewhere);
    frame(&mut app, vec![]);
    assert!(
        control_quick_range(&app).is_some(),
        "Escape in the other window leaves the settled range and its bar"
    );

    app.runtime.tabs.select(2);
    frame(&mut app, vec![]);
    assert!(
        !app.surfaces.drawing_chrome.quick_range_read().present(),
        "another tab in front of its own window drops it"
    );
}

/// A call moves a held range's tab to the other window, or covers it with Home,
/// so its chart never sees the button go up: no left click may stay held back.
/// The row with no range shows that the same click rests an order.
#[test]
fn market_windows_answer_left_clicks_after_a_held_range_loses_its_release() {
    use quantick_control::wire::WireU64;
    use quantick_control_handlers::market_windows::{AttachInput, NativeWindowHost, TabOperation};
    let mut missed = vec![];
    for (held, dragged, home) in [
        (false, false, false),
        (true, false, false),
        (true, true, false),
        (true, true, true),
    ] {
        let (mut app, ctx, child, _ends) = range_windows();
        let frame = |app: &mut QuantickApp, at: WindowId, events: Vec<egui::Event>| {
            for window in [WindowId::ROOT, child] {
                let events = if window == at { events.clone() } else { vec![] };
                let input = viewport_input(window, 1.0, egui::Pos2::ZERO, events);
                paint_window_with(app, &ctx, window, input);
            }
            super::super::native_windows::present(app, WindowId::ROOT);
        };
        frame(&mut app, WindowId::ROOT, vec![]);
        let (_, start, end) = quick_range_ends(&app);
        let press = vec![
            egui::Event::PointerMoved(start),
            secondary_button(start, true),
        ];
        if held {
            frame(&mut app, WindowId::ROOT, press);
        }
        if dragged {
            let moved = vec![egui::Event::PointerMoved(end)];
            frame(&mut app, WindowId::ROOT, moved);
        }
        let range = app.surfaces.drawing_chrome.quick_range_read().held();
        assert_eq!(range, held);

        let attach = AttachInput {
            tab_id: WireU64::new(app.runtime.tabs.id_at(0)),
            window_id: WireU64::new(child.0),
            position: WireU64::new(0),
        };
        if home {
            quantick_control_handlers::home_tab::show_home(app.as_window());
        } else {
            app.operate_market_tabs(TabOperation::Attach(attach))
                .unwrap();
        }
        frame(&mut app, WindowId::ROOT, vec![]);
        frame(&mut app, WindowId::ROOT, vec![secondary_button(end, false)]);

        let charts = [child, WindowId::ROOT];
        for window in charts.into_iter().take(if home { 1 } else { 2 }) {
            super::super::native_windows::present(&mut app, window);
            let tab = app.active_tab_mut();
            let plot = tab.flow_pane.frame.chart_area.expect("a chart").egui();
            let limit = quantick_trading::EntryKind::Limit;
            // A last trade above the click, in cents: a buy there can rest.
            let mut live = trade(201);
            live.price = Decimal::new(10185, 2);
            tab.ingest_live_trade_at(&live, live.timestamp_ms);
            tab.paper.arm_for_tests(quantick_engine::Side::Buy, limit);
            let at = egui::pos2(plot.center().x, plot.bottom() - 60.0);
            for pressed in [true, false] {
                frame(&mut app, window, press_at(at, pressed));
            }
            super::super::native_windows::present(&mut app, window);
            if app.active_tab().paper.working_orders().len() != 1 {
                missed.push(format!(
                    "held {held}, dragged {dragged}, home {home}: {window:?}"
                ));
            }
        }
    }
    assert!(missed.is_empty(), "clicks unanswered: {missed:#?}");
}

/// Unfocused detached paint must not disturb focused popups or render Alerts.
#[test]
fn market_windows_keep_bar_switch_confirm_and_popover_on_focused_window() {
    use super::super::native_windows::viewport;
    use quantick_ui_model::feed_notice::Intent::InitializeOpen;
    let (mut app, ctx, child, _ends) = range_windows();
    let paint_both = |app: &mut QuantickApp, events| {
        let input = viewport_input(WindowId::ROOT, 1.0, egui::Pos2::ZERO, events);
        paint_window_with(app, &ctx, WindowId::ROOT, input);
        paint_window(app, &ctx, child, 1.0, egui::pos2(-1920.0, 0.0));
        super::super::native_windows::present(app, WindowId::ROOT);
    };
    paint_both(&mut app, vec![]);
    for ch in ["1", "5", "m"] {
        paint_both(&mut app, vec![egui::Event::Text(ch.into())]);
    }
    let open = app.surfaces.bar_switch.model_state.open();
    assert_eq!(open.map(|o| o.query.as_str()), Some("15m"));
    paint_both(&mut app, vec![key_press(egui::Key::Escape)]);
    let flow = &mut app.active_tab_mut().flow_pane.drawings;
    flow.place(drawing_tool("horizontal-line"), ChartPoint::at(5.0, 100.5));
    flow.set_selected_locked(true);
    app.surfaces.drawing_chrome.edit().set_delete_confirm(true);
    for _ in 0..3 {
        paint_both(&mut app, vec![]);
    }
    let chrome = &app.surfaces.drawing_chrome;
    assert!(chrome.delete_confirm() && chrome.context_bar().last_rect().is_some());
    let color = chrome.context_bar().color_rect().expect("color").center();
    paint_both(&mut app, press_at(color, true));
    paint_both(&mut app, press_at(color, false));
    paint_both(&mut app, vec![]);
    assert!(app.surfaces.drawing_chrome.context_bar().popover_open());
    let tab = app.runtime.tabs.active_id();
    let chip = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(20.0, 20.0));
    _ = quantick_control_handlers::alerts::AlertDefinitionsPort::alert_open(&mut app.owners());
    paint_window(&mut app, &ctx, WindowId::ROOT, 1.0, egui::Pos2::ZERO);
    app.surfaces.feed_notice.update(InitializeOpen(tab));
    app.chrome.feed_drawn.chip = Some(chip);
    paint_window(&mut app, &ctx, child, 1.0, egui::pos2(-1920.0, 0.0));
    assert_eq!(app.surfaces.feed_notice.model_state.open(), Some(tab));
    assert_eq!(app.chrome.feed_drawn.chip, Some(chip));
    let id = |w| egui::Id::unique((viewport(w), "alerts_manager_panel"));
    assert!(crate::dock::panel_rect(&ctx, id(WindowId::ROOT)).is_some());
    assert!(crate::dock::panel_rect(&ctx, id(child)).is_none());
}

/// Issue #2889: layout popovers are scoped per window with viewport-salted
/// egui ids so a detached sibling cannot dismiss or share the other's picker.
#[test]
fn market_windows_keep_layout_picker_independent_across_detach_and_return() {
    use super::super::native_windows::viewport;
    use quantick_workspace::canvas::preset;
    use std::{cell::RefCell, rc::Rc};
    struct ResetRenderer(egui::Context);
    impl Drop for ResetRenderer {
        fn drop(&mut self) {
            self.0.set_embed_viewports(true);
            egui::Context::set_immediate_viewport_renderer(|_, _| {
                panic!("unexpected immediate renderer after test cleanup");
            });
        }
    }
    let (mut app, ctx, child, _ends) = range_windows();
    let _reset = ResetRenderer(ctx.clone());
    let pending: Rc<RefCell<egui::ViewportIdMap<Vec<egui::Event>>>> = Default::default();
    let areas: Rc<RefCell<egui::ViewportIdMap<(Option<egui::Rect>, Option<egui::Rect>)>>> =
        Default::default();
    let root_vp = viewport(WindowId::ROOT);
    let child_vp = viewport(child);
    let id_of = |vp| egui::Id::unique(("layout_popover", vp));
    let pending_cb = Rc::clone(&pending);
    let areas_cb = Rc::clone(&areas);
    ctx.set_embed_viewports(false);
    egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
        let mut input = viewport_input(
            WindowId::ROOT,
            1.0,
            egui::pos2(-1920.0, 0.0),
            pending_cb
                .borrow_mut()
                .remove(&viewport.ids.this)
                .unwrap_or_default(),
        );
        input.viewport_id = viewport.ids.this;
        let info = input.viewports.entry(viewport.ids.this).or_default();
        info.parent = Some(viewport.ids.parent);
        info.native_pixels_per_point = Some(1.0);
        info.inner_rect = Some(egui::Rect::from_min_size(
            egui::pos2(-1920.0, 0.0),
            TEST_WINDOW,
        ));
        let _ = ctx.test_pass(input, |ctx| {
            ctx.root_ui(|ui| (viewport.viewport_ui_cb)(ui));
            let pair = ctx.memory(|m| (m.area_rect(id_of(root_vp)), m.area_rect(id_of(child_vp))));
            areas_cb.borrow_mut().insert(viewport.ids.this, pair);
        });
    });
    let frame = |app: &mut QuantickApp, target: WindowId, events: Vec<egui::Event>| {
        let root_events = if target == WindowId::ROOT {
            events
        } else {
            pending.borrow_mut().insert(viewport(target), events);
            Vec::new()
        };
        let now = frame_instant(&ctx);
        let _ = ctx.test_pass(
            viewport_input(WindowId::ROOT, 1.0, egui::Pos2::ZERO, root_events),
            |ctx| {
                let pair =
                    ctx.memory(|m| (m.area_rect(id_of(root_vp)), m.area_rect(id_of(child_vp))));
                areas.borrow_mut().insert(root_vp, pair);
                ctx.root_ui(|ui| app.draw_frame(ui, now));
            },
        );
        super::super::native_windows::present(app, WindowId::ROOT);
    };
    let click = |app: &mut QuantickApp, win: WindowId, pos: egui::Pos2| {
        frame(app, win, press_at(pos, true));
        frame(app, win, press_at(pos, false));
    };
    let button_of = |app: &mut QuantickApp, win: WindowId| {
        app.surfaces
            .chrome_toolbar
            .scoped(win.0)
            .1
            .capsule
            .miniature
            .center()
    };
    let layout_open = |app: &mut QuantickApp, win: WindowId| {
        app.surfaces
            .canvas_popovers
            .scoped(win.0)
            .0
            .projection()
            .layout_open
    };
    let preset_of = |app: &mut QuantickApp, win: WindowId| {
        super::super::native_windows::present(app, win);
        app.active_tab().canvas.state.preset()
    };
    let control_center = |app: &QuantickApp, id: &str| {
        app.chrome
            .toolbar_controls
            .iter()
            .find(|c| c.id == id)
            .unwrap_or_else(|| panic!("missing control {id}"))
            .rect
            .center()
    };

    frame(&mut app, WindowId::ROOT, vec![]);
    let root_before = preset_of(&mut app, WindowId::ROOT);
    let child_before = preset_of(&mut app, child);

    // 1. Open in root while detached: stays open across frames, child closed.
    let root_btn = button_of(&mut app, WindowId::ROOT);
    click(&mut app, WindowId::ROOT, root_btn);
    for _ in 0..3 {
        frame(&mut app, WindowId::ROOT, vec![]);
    }
    assert!(layout_open(&mut app, WindowId::ROOT));
    assert!(!layout_open(&mut app, child));
    assert!(areas.borrow()[&root_vp].0.is_some());
    assert!(areas.borrow()[&root_vp].1.is_none());
    assert!(areas.borrow()[&child_vp].0.is_none());
    assert!(areas.borrow()[&child_vp].1.is_none());

    // 2. Open in child too: both stay open with viewport-salted rects.
    let child_btn = button_of(&mut app, child);
    click(&mut app, child, child_btn);
    for _ in 0..3 {
        frame(&mut app, child, vec![]);
    }
    assert!(layout_open(&mut app, WindowId::ROOT));
    assert!(layout_open(&mut app, child));
    assert!(areas.borrow()[&root_vp].0.is_some());
    assert!(areas.borrow()[&child_vp].1.is_some());

    // 3. Home in root closes root's picker without dismissing child's.
    super::super::native_windows::present(&mut app, WindowId::ROOT);
    quantick_control_handlers::home_tab::show_home(app.as_window());
    for _ in 0..2 {
        frame(&mut app, WindowId::ROOT, vec![]);
    }
    assert!(!layout_open(&mut app, WindowId::ROOT));
    assert!(layout_open(&mut app, child));
    super::super::native_windows::present(&mut app, WindowId::ROOT);
    app.chrome.title_bar.surface.show_market();
    frame(&mut app, child, vec![]);

    // 4. Choosing a layout in child changes only child.
    let child_pick = control_center(&app, "toolbar.layout_popover.charts-2");
    click(&mut app, child, child_pick);
    for _ in 0..2 {
        frame(&mut app, child, vec![]);
    }
    assert_eq!(preset_of(&mut app, child), preset("charts-2"));
    assert_eq!(preset_of(&mut app, WindowId::ROOT), root_before);
    assert_ne!(child_before, preset("charts-2"));

    // 5. Return the detached tab (closing child): root's scope still works and
    //    the closed window's scope is pruned.
    let child_tab = app.runtime.tabs.windows().window(child).unwrap().selected();
    app.runtime
        .tabs
        .transfer_tab(child_tab, TransferTarget::Window(WindowId::ROOT), 1)
        .unwrap();
    assert!(app.runtime.tabs.windows().window(child).is_none());
    frame(&mut app, WindowId::ROOT, vec![]);
    assert!(
        !layout_open(&mut app, child),
        "closing child prunes its popover scope"
    );
    let root_btn = button_of(&mut app, WindowId::ROOT);
    click(&mut app, WindowId::ROOT, root_btn);
    frame(&mut app, WindowId::ROOT, vec![]);
    assert!(layout_open(&mut app, WindowId::ROOT));
    let root_pick = control_center(&app, "toolbar.layout_popover.charts-2");
    click(&mut app, WindowId::ROOT, root_pick);
    frame(&mut app, WindowId::ROOT, vec![]);
    assert_eq!(preset_of(&mut app, WindowId::ROOT), preset("charts-2"));
}
