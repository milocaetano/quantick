//! Exercise the painted title-strip controls with actual pointer input.
use super::super::title_bar::{HEIGHT, WINDOW_BUTTON_WIDTH};
use super::*;
use crate::panel_test_support::ShowInRoot as _;
use crate::panel_test_support::TestPass as _;
use quantick_control_handlers::market_windows::NativeWindowHost as _;

fn sized(app: &mut QuantickApp, ctx: &egui::Context, width: f32) -> egui::FullOutput {
    run_frame_sized(
        app,
        ctx,
        egui::vec2(width, 760.0),
        Vec::new(),
        egui::Modifiers::NONE,
    )
}

#[test]
fn title_bar_narrow_overflow_keeps_selection_plus_and_window_buttons_reachable() {
    let (mut app, _, _, _) = test_app();
    let ctx = egui::Context::default();
    let _second = open_second_tab(&mut app, &ctx, "ETHUSDT");
    let identities: Vec<_> = app.runtime.tabs.iter_with_ids().map(|(id, _)| id).collect();
    for width in [1200.0, 300.0] {
        for _ in 0..3 {
            sized(&mut app, &ctx, width);
        }
        let title = &app.chrome.title_bar;
        assert!(
            title
                .strip
                .tabs
                .iter()
                .any(|(index, _)| *index == app.runtime.tabs.active_index())
        );
        for (_, rect) in &title.strip.tabs {
            assert_eq!(rect.height(), crate::tabstrip::CHIP_HEIGHT);
            if width >= 1200.0 {
                // Room to spare: each tab hugs its content, with no stretch gap.
                let hug = (40.0..150.0).contains(&rect.width());
                assert!(hug, "a tab hugs its content: {}", rect.width());
            }
        }
        let plus = title.strip.add.unwrap();
        assert_eq!(plus.height(), crate::tabstrip::CHIP_HEIGHT);
        assert!(
            plus.right() <= width && plus.bottom() <= HEIGHT,
            "plus remains on the title row: {plus:?}"
        );
        for (id, rect) in &title.controls {
            if matches!(*id, "minimize" | "maximize" | "close") {
                assert_eq!(rect.width(), WINDOW_BUTTON_WIDTH);
                assert!(rect.height() >= crate::tabstrip::CHIP_HEIGHT);
            }
            assert!(
                rect.right() <= width && rect.bottom() <= HEIGHT,
                "native control is reachable: {rect:?}"
            );
            assert!(
                !rect.intersects(plus),
                "{id} {rect:?} overlaps plus {plus:?}"
            );
        }
    }
    let overflow = app.chrome.title_bar.strip.overflow.unwrap().center();
    click_sized(&mut app, &ctx, egui::vec2(300.0, 760.0), overflow);
    let output = sized(&mut app, &ctx, 300.0);
    let first_label = app.runtime.tabs[0].core.chip_label().to_owned();
    let target = painted_text_center(&output, &first_label).expect("overflow names hidden market");
    click_sized(&mut app, &ctx, egui::vec2(300.0, 760.0), target);
    assert_eq!(app.runtime.tabs.active_index(), 0);
    sized(&mut app, &ctx, 300.0);
    assert!(
        app.chrome
            .title_bar
            .strip
            .tabs
            .iter()
            .any(|(index, _)| *index == 0)
    );
    assert_eq!(
        app.runtime
            .tabs
            .iter_with_ids()
            .map(|(id, _)| id)
            .collect::<Vec<_>>(),
        identities
    );
    let plus = app.chrome.title_bar.strip.add.unwrap().center();
    click_sized(&mut app, &ctx, egui::vec2(300.0, 760.0), plus);
    assert!(app.surfaces.market_palette.model_state.is_open());
}

#[test]
fn title_bar_window_requests_emit_native_commands_without_mutating_markets() {
    use quantick_control_handlers::wire::native_window::WindowState;
    let (mut app, _, _, _) = test_app();
    let ctx = egui::Context::default();
    let identity = app.runtime.tabs.active_id();
    for state in [
        WindowState::Maximized,
        WindowState::Normal,
        WindowState::Minimized,
    ] {
        app.request_native_window(state).unwrap();
        let output = sized(&mut app, &ctx, 1200.0);
        let commands: Vec<_> = output
            .viewport_output
            .values()
            .flat_map(|viewport| &viewport.commands)
            .collect();
        assert!(commands.iter().any(|command| match state {
            WindowState::Maximized => matches!(command, egui::ViewportCommand::Maximized(true)),
            WindowState::Normal => matches!(command, egui::ViewportCommand::Maximized(false)),
            WindowState::Minimized => matches!(command, egui::ViewportCommand::Minimized(true)),
        }));
        assert_eq!(app.runtime.tabs.active_id(), identity);
        assert_eq!(app.runtime.tabs.len(), 1);
    }
}

#[test]
fn title_bar_native_clicks_traverse_registered_view_model_and_host() {
    for (control, maximized, clicks, expected) in [
        ("minimize", false, 1, egui::ViewportCommand::Minimized(true)),
        ("maximize", false, 1, egui::ViewportCommand::Maximized(true)),
        ("maximize", true, 1, egui::ViewportCommand::Maximized(false)),
        ("drag", false, 2, egui::ViewportCommand::Maximized(true)),
        ("drag", true, 2, egui::ViewportCommand::Maximized(false)),
    ] {
        let (mut app, _, _, _) = test_app();
        let ctx = egui::Context::default();
        let identity = app.runtime.tabs.active_id();
        fn frame(
            app: &mut QuantickApp,
            ctx: &egui::Context,
            maximized: bool,
            events: Vec<egui::Event>,
            time: f64,
        ) -> egui::FullOutput {
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200.0, 760.0),
                )),
                events,
                time: Some(time),
                ..Default::default()
            };
            input
                .viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .maximized = Some(maximized);
            ctx.test_pass(input, |ctx| {
                let _ = ctx.root_ui(|ui| {
                    super::super::title_bar::draw(
                        ui,
                        (&app.runtime, &app.config),
                        &mut app.chrome.title_bar,
                        &mut app.surfaces,
                    )
                });
            })
        }
        frame(&mut app, &ctx, maximized, Vec::new(), 1.0);
        let at = app
            .chrome
            .title_bar
            .controls
            .iter()
            .find(|(id, _)| *id == control)
            .unwrap()
            .1
            .center();
        let mut native = Vec::new();
        for click in 0..clicks {
            for pressed in [true, false] {
                let output = frame(
                    &mut app,
                    &ctx,
                    maximized,
                    vec![egui::Event::PointerMoved(at), pointer_button(at, pressed)],
                    1.1 + f64::from(click) * 0.1 + if pressed { 0.0 } else { 0.02 },
                );
                native.extend(
                    output
                        .viewport_output
                        .into_values()
                        .flat_map(|viewport| viewport.commands),
                );
            }
        }
        assert_eq!(
            native
                .iter()
                .filter(|command| **command == expected)
                .count(),
            1,
            "{control}, maximized={maximized}: {native:?}"
        );
        if control != "minimize" {
            assert!(native.contains(&egui::ViewportCommand::Minimized(false)));
        }
        assert!(!native.contains(&egui::ViewportCommand::Close));
        assert_eq!(app.runtime.tabs.active_id(), identity);
        assert_eq!(app.runtime.tabs.len(), 1);
    }
}

#[test]
fn title_bar_drag_space_never_covers_market_widgets_and_close_keeps_last_market() {
    let (mut app, _, _, _) = test_app();
    let ctx = egui::Context::default();
    sized(&mut app, &ctx, 1200.0);
    let drag = app
        .chrome
        .title_bar
        .controls
        .iter()
        .find(|(id, _)| *id == "drag")
        .unwrap()
        .1;
    for (_, tab) in &app.chrome.title_bar.strip.tabs {
        assert!(!drag.intersects(*tab));
    }
    let plus = app.chrome.title_bar.strip.add.unwrap();
    assert!(
        !drag.intersects(plus),
        "drag {drag:?} overlaps plus {plus:?}"
    );
    let at = app.chrome.title_bar.strip.tabs[0].1.center();
    for events in [
        vec![egui::Event::PointerMoved(at), pointer_button(at, true)],
        vec![egui::Event::PointerMoved(at + egui::vec2(8.0, 0.0))],
        vec![pointer_button(at + egui::vec2(8.0, 0.0), false)],
    ] {
        let output = run_frame_sized(
            &mut app,
            &ctx,
            egui::vec2(1200.0, 760.0),
            events,
            egui::Modifiers::NONE,
        );
        assert!(
            !output
                .viewport_output
                .values()
                .flat_map(|viewport| &viewport.commands)
                .any(|command| matches!(command, egui::ViewportCommand::StartDrag))
        );
    }
    app.apply_tab_action(TabAction::Close(0));
    assert_eq!(app.runtime.tabs.len(), 1);
    let output = run_frame_sized(
        &mut app,
        &ctx,
        egui::vec2(1200.0, 760.0),
        vec![
            egui::Event::PointerMoved(drag.center()),
            pointer_button(drag.center(), true),
        ],
        egui::Modifiers::NONE,
    );
    assert!(
        !output
            .viewport_output
            .values()
            .flat_map(|viewport| &viewport.commands)
            .any(|command| matches!(command, egui::ViewportCommand::Close))
    );
    let output = run_frame_sized(
        &mut app,
        &ctx,
        egui::vec2(1200.0, 760.0),
        vec![egui::Event::PointerMoved(
            drag.center() + egui::vec2(8.0, 0.0),
        )],
        egui::Modifiers::NONE,
    );
    assert!(
        output
            .viewport_output
            .values()
            .flat_map(|viewport| &viewport.commands)
            .any(|command| matches!(command, egui::ViewportCommand::StartDrag))
    );
}

#[test]
fn title_bar_idle_frames_preserve_text_focus_and_native_close_uses_normal_shutdown_command() {
    let (mut app, _, _, _) = test_app();
    let ctx = egui::Context::default();
    sized(&mut app, &ctx, 1200.0);
    let focus = egui::Id::unique("title_bar_focus_probe");
    let mut draft = String::from("original");
    for frame in 0..2 {
        let _ = ctx.test_pass(egui::RawInput::default(), |ctx| {
            let _ = ctx.root_ui(|ui| {
                super::super::title_bar::draw(
                    ui,
                    (&app.runtime, &app.config),
                    &mut app.chrome.title_bar,
                    &mut app.surfaces,
                )
            });
            egui::CentralPanel::default().show_in_root(ctx, |ui| {
                let field = ui.add(egui::TextEdit::singleline(&mut draft).id(focus));
                if frame == 0 {
                    field.request_focus();
                }
            });
        });
        assert!(ctx.memory(|memory| memory.has_focus(focus)));
    }
    let close = app
        .chrome
        .title_bar
        .controls
        .iter()
        .find(|(id, _)| *id == "close")
        .unwrap()
        .1
        .center();
    run_frame_sized(
        &mut app,
        &ctx,
        egui::vec2(1200.0, 760.0),
        vec![
            egui::Event::PointerMoved(close),
            pointer_button(close, true),
        ],
        egui::Modifiers::NONE,
    );
    let output = run_frame_sized(
        &mut app,
        &ctx,
        egui::vec2(1200.0, 760.0),
        vec![pointer_button(close, false)],
        egui::Modifiers::NONE,
    );
    assert!(
        output
            .viewport_output
            .values()
            .flat_map(|viewport| &viewport.commands)
            .any(|command| matches!(command, egui::ViewportCommand::Close))
    );
    assert_eq!(app.runtime.tabs.len(), 1);
}

#[test]
fn title_bar_inactive_close_target_keeps_hover_and_never_closes_the_last_market() {
    let (mut app, _, _, _) = test_app();
    let ctx = egui::Context::default();
    let _second = open_second_tab(&mut app, &ctx, "ETHUSDT");
    let selected = app.runtime.tabs.active_id();
    sized(&mut app, &ctx, 1200.0);
    let first = app
        .chrome
        .title_bar
        .strip
        .tabs
        .iter()
        .find(|(index, _)| *index == 0)
        .unwrap()
        .1;
    let close = egui::pos2(
        first.right() + 4.0 + quantick_session::tab_chip::CLOSE_TARGET_PT / 2.0,
        first.center().y,
    );
    run_frame_sized(
        &mut app,
        &ctx,
        egui::vec2(1200.0, 760.0),
        vec![egui::Event::PointerMoved(first.center())],
        egui::Modifiers::NONE,
    );
    click_sized(&mut app, &ctx, egui::vec2(1200.0, 760.0), close);
    assert_eq!(app.runtime.tabs.len(), 1);
    assert_eq!(app.runtime.tabs.active_id(), selected);
    sized(&mut app, &ctx, 1200.0);
    let last = app.chrome.title_bar.strip.tabs[0].1;
    click_sized(
        &mut app,
        &ctx,
        egui::vec2(1200.0, 760.0),
        egui::pos2(
            last.right() + 4.0 + quantick_session::tab_chip::CLOSE_TARGET_PT / 2.0,
            last.center().y,
        ),
    );
    assert_eq!(app.runtime.tabs.len(), 1);
}

#[test]
fn title_bar_accepts_degenerate_client_widths_without_negative_widget_sizes() {
    let (mut app, _, _, _) = test_app();
    let ctx = egui::Context::default();
    for width in [1.0, 50.0, 200.0, 300.0] {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(width, 100.0),
            )),
            ..Default::default()
        };
        let _ = ctx.test_pass(input, |ctx| {
            let _ = ctx.root_ui(|ui| {
                super::super::title_bar::draw(
                    ui,
                    (&app.runtime, &app.config),
                    &mut app.chrome.title_bar,
                    &mut app.surfaces,
                )
            });
        });
        assert!(
            app.chrome
                .title_bar
                .controls
                .iter()
                .all(|(_, rect)| rect.is_finite() && rect.right() <= width)
        );
        assert_eq!(app.runtime.tabs.len(), 1);
    }
}

#[test]
fn minimized_nonzero_client_preserves_canvas_while_feeds_and_workers_progress() {
    let (mut app, first, _, _) = test_app();
    let ctx = egui::Context::default();
    let second = open_second_tab(&mut app, &ctx, "ETHUSDT");
    for tab in app.runtime.tabs.iter_mut() {
        tab.set_layout(CanvasLayout::TimeAndFlow);
        tab.canvas.split_fraction = 0.35;
    }
    app.runtime.tabs.select(0);
    settled_frame(&mut app, &ctx);
    let layout = |app: &QuantickApp| {
        app.runtime
            .tabs
            .iter_with_ids()
            .map(|(id, tab)| {
                (
                    id,
                    tab.canvas.layout,
                    tab.canvas.split_fraction,
                    tab.canvas.folds().0,
                    tab.canvas.folds().1,
                    tab.focused_side(),
                    tab.panes().map(|(pane, _)| pane.id).collect::<Vec<_>>(),
                )
            })
            .collect::<Vec<_>>()
    };
    let before = layout(&app);
    let workers = |app: &QuantickApp| {
        app.runtime
            .tabs
            .iter()
            .map(|tab| tab.tape().worker_progress())
            .collect::<Vec<_>>()
    };
    let worker_before = workers(&app);
    let live_before: Vec<_> = app
        .runtime
        .tabs
        .iter()
        .map(|tab| tab.link.live_trades)
        .collect();
    let channels: Vec<_> = app
        .runtime
        .tabs
        .iter()
        .map(|tab| tab.link.commands.clone())
        .collect();
    app.active_tab_mut()
        .tape_mut()
        .switch_layer(quantick_layers::OrderflowSwitch::TapeOnly, true);
    for index in 1..=3 {
        first.try_send(FeedEvent::Live(trade(index))).unwrap();
        second
            .events
            .try_send(FeedEvent::Live(trade(index)))
            .unwrap();
        // Undecorated Windows iconic client: 237x39 physical pixels at 144 DPI.
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(158.0, 26.0),
            )),
            time: Some(10.0 + index as f64),
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .minimized = Some(true);
        let _ = ctx.test_pass(input, |ctx| {
            ctx.root_ui(|ui| app.draw_frame(ui, frame_instant(ctx)))
        });
        assert_eq!(
            layout(&app),
            before,
            "iconic geometry cannot become a saved layout"
        );
    }
    settle_workers(&mut app);
    for ((before, after), (tab, channel)) in worker_before
        .iter()
        .zip(workers(&app))
        .zip(app.runtime.tabs.iter().zip(channels))
    {
        assert_eq!(before.instance, after.instance);
        assert!(after.counts.retired > before.counts.retired);
        assert!(channel.same_channel(&tab.link.commands));
    }
    assert_eq!(
        app.runtime
            .tabs
            .iter()
            .map(|tab| tab.link.live_trades)
            .collect::<Vec<_>>(),
        live_before
            .iter()
            .map(|count| count + 3)
            .collect::<Vec<_>>()
    );
    assert_eq!(
        app.active_tab().tape().lane_now_ms(),
        Some(trade(1).timestamp_ms + 2_000),
        "the live tape clock advances with the two elapsed input seconds"
    );
    sized(&mut app, &ctx, TEST_WINDOW.x);
    assert_eq!(
        layout(&app),
        before,
        "restoring preserves the original split"
    );
}
