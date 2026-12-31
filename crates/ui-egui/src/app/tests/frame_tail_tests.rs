use super::*;
use crate::panel_test_support::TestPass as _;
use crate::paper_report::{ReportHarness as _, ReportTestControls as _};

const WINDOW: egui::Vec2 = egui::vec2(2000.0, 1200.0);

pub(super) fn print(id: u64, price: i64) -> quantick_engine::Trade {
    quantick_engine::Trade {
        agg_id: id,
        timestamp_ms: 1_700_000_000_000 + id as i64 * 1000,
        price: Decimal::from(price),
        quantity: Decimal::ONE,
        side: quantick_engine::Side::Buy,
    }
}

fn frame(
    app: &mut QuantickApp,
    ctx: &egui::Context,
    events: Vec<egui::Event>,
    spawn: &mut quantick_session::tab_shell::LiveSpawn<'_, quantick_feed::FeedHandle>,
    late: bool,
) -> egui::FullOutput {
    let now = frame_instant(ctx);
    ctx.test_pass(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, WINDOW)),
            events,
            ..Default::default()
        },
        |ctx| {
            if late {
                use quantick_chart_interaction::frame_tail_plan::FrameTailStage::*;
                ctx.root_ui(|ui| {
                    app.draw_frame_test_order(
                        ui,
                        now,
                        spawn,
                        [
                            SettlePaperPanels,
                            DrawPaperReport,
                            ApplyNoticeAction,
                            PublishFeedPopup,
                        ],
                    )
                });
            } else {
                ctx.root_ui(|ui| {
                    app.draw_frame_test_order(
                        ui,
                        now,
                        spawn,
                        quantick_chart_interaction::frame_tail_plan::FrameTailPlan::stages(),
                    )
                });
            }
        },
    )
}

fn report_text(ctx: &egui::Context, output: &egui::FullOutput) -> Vec<String> {
    let area = ctx
        .memory(|memory| memory.area_rect(egui::Id::unique("Simulated performance")))
        .expect("the real report window is visible");
    assert!(area.is_positive(), "actual report area: {area:?}");
    fn collect(shape: &egui::Shape, area: egui::Rect, clip: egui::Rect, found: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(text)
                if area.contains(text.pos) && clip.contains_rect(text.visual_bounding_rect()) =>
            {
                found.push(text.galley.text().to_owned());
            }
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    collect(shape, area, clip, found);
                }
            }
            _ => {}
        }
    }
    let mut found = Vec::new();
    for shape in &output.shapes {
        collect(&shape.shape, area, shape.clip_rect, &mut found);
    }
    assert!(found.iter().any(|text| text == "Trading performance"));
    found
}

fn reload_case(late: bool, failed: bool) -> egui::Rect {
    let ctx = egui::Context::default();
    pin_frame_clock(&ctx);
    let (mut app, _commands) = app_with_history(50);
    let directory = gateway_test_directory("frame-tail-reload");
    enable_test_gateway(&mut app, &ctx, &directory, 4);
    let dir = crate::scratch::ScratchDir::new("frame-tail-reload");
    let calls = std::cell::Cell::new(0);
    let mut endpoints = Vec::new();
    let mut spawn = |feed: &quantick_stores::config::FeedConfig,
                     symbol: &str,
                     _settings: &quantick_sources::config::MetaTraderSettings,
                     _cache| {
        assert_eq!(feed.provider, ProviderKind::Binance);
        assert_eq!(symbol, "TESTUSDT");
        calls.set(calls.get() + 1);
        let (feed, ends) = stub_feed();
        endpoints.push(ends);
        feed
    };
    let _ = frame(&mut app, &ctx, Vec::new(), &mut spawn, late);
    let drawing;
    {
        let pane = &mut app.active_tab_mut().flow_pane;
        let rectangle = drawing_tool("rectangle");
        pane.drawings
            .place(rectangle, quantick_drawings::ChartPoint::at(0.0, 90.0));
        pane.drawings
            .place(rectangle, quantick_drawings::ChartPoint::at(60.0, 120.0));
        drawing = pane.drawings.items().last().unwrap().id;
    }
    let form = quantick_strategy::presets::StoredPreset::starting_point(quantick_engine::Side::Buy);
    app.runtime
        .tabs
        .runtime_mut(app.runtime.tabs.active_index())
        .arm_strategy_instance(
            &mut *app.audio.alerts,
            pane::PaneSide::Flow,
            drawing,
            &form,
            "tail reset".to_owned(),
        )
        .unwrap();
    {
        let symbol = app.active_tab().core.symbol.clone();
        let paper = &mut app.active_tab_mut().paper;
        paper.redirect_history_dir(dir.path().to_path_buf());
        if failed {
            std::fs::write(dir.path().join(&symbol), b"not a directory").unwrap();
        }
        paper.set_symbol(&symbol);
        paper.seed(&print(0, 100));
        paper.market(quantick_engine::Side::Buy);
        paper.on_trade(&print(1, 100));
        paper.on_trade(&print(2, 105));
        assert!(paper.position_summary().is_some());
        let (report, env) = paper.report_parts();
        report.set_report_list_open(true);
        report.open(&env);
    }
    app.active_tab_mut().link.notice =
        FeedNotice::attention("Fixture transport is paused", "Choose how to recover.");
    app.surfaces
        .feed_notice
        .update(quantick_ui_model::feed_notice::Intent::InitializeOpen(
            app.runtime.tabs.active_id(),
        ));
    for _ in 0..3 {
        let _ = frame(&mut app, &ctx, Vec::new(), &mut spawn, late);
    }
    // The report and the popup's chip move with the book worker's
    // publication: land it before reading either, and click where two
    // consecutive frames agree the button is.
    settle_workers(&mut app);
    let mut output = frame(&mut app, &ctx, Vec::new(), &mut spawn, late);
    assert!(
        report_text(&ctx, &output)
            .iter()
            .any(|s| s == "No saved trades for this filter.")
    );
    let before_click = ctx
        .memory(|memory| memory.area_rect(egui::Id::unique("Simulated performance")))
        .unwrap();
    let at = painted_text_center(&output, "Reload").expect("actual popup Reload button");
    output = frame(&mut app, &ctx, Vec::new(), &mut spawn, late);
    assert_eq!(
        painted_text_center(&output, "Reload"),
        Some(at),
        "the Reload button holds still before the click"
    );
    let click = vec![
        egui::Event::PointerMoved(at),
        pointer_button(at, true),
        pointer_button(at, false),
    ];
    let clicked = frame(&mut app, &ctx, click, &mut spawn, late);
    assert!(app.active_tab().paper.position_summary().is_none());
    assert_eq!(app.surfaces.feed_notice.model_state.open(), None);
    assert!(matches!(
        app.active_tab()
            .anchors_on(crate::pane::PaneSide::Flow)
            .expect("the pane has held a strategy")
            .for_drawing(drawing)
            .unwrap()
            .armed
            .state(),
        quantick_strategy::ArmedState::Disarmed {
            reason: quantick_strategy::DisarmReason::TimelineReset
        }
    ));
    let saved = quantick_paper::report::load_history(dir.path(), Some("TESTUSDT"), &[]);
    assert_eq!(saved.rows.len(), usize::from(!failed));
    if !failed {
        let closed = &saved.rows[0].trade;
        assert_eq!(closed.entry_price, Decimal::from(100));
        assert_eq!(closed.exit_price, Decimal::from(105));
        assert_eq!(closed.closed_ms, print(2, 105).timestamp_ms);
        assert_eq!(closed.exit_reason.as_str(), "reset");
    }
    // The close is read beside the frame: asked for by the tail after the
    // drain that closed it, painted by the next frame.
    let clicked = if late || failed {
        clicked
    } else {
        settle_workers(&mut app);
        frame(&mut app, &ctx, Vec::new(), &mut spawn, late)
    };
    let visible = report_text(&ctx, &clicked);
    if late || failed {
        assert!(
            visible
                .iter()
                .any(|s| s == "No saved trades for this filter.")
        );
        assert!(!visible.iter().any(|s| s == "100 \u{2192} 105"));
    } else {
        assert!(
            visible.iter().any(|s| s == "TRADES BEHIND THIS CURVE"),
            "{visible:?}"
        );
        assert!(
            visible.iter().any(|s| s == "100 \u{2192} 105"),
            "actual saved round trip is painted: {visible:?}"
        );
        assert!(
            visible.iter().any(|s| s == "reset"),
            "actual reset reason is painted"
        );
        assert!(
            !visible
                .iter()
                .any(|s| s == "No saved trades for this filter.")
        );
    }
    assert_eq!(
        app.active_tab()
            .paper
            .report_state()
            .snapshot()
            .unwrap()
            .rows
            .len(),
        usize::from(!late && !failed)
    );
    if failed {
        assert!(
            app.surfaces
                .toast
                .model_state
                .message()
                .unwrap()
                .contains("could not save")
        );
    }
    frame(&mut app, &ctx, Vec::new(), &mut spawn, late);
    settle_workers(&mut app);
    let following = frame(&mut app, &ctx, Vec::new(), &mut spawn, late);
    let following_text = report_text(&ctx, &following);
    assert_eq!(
        following_text.iter().any(|s| s == "100 \u{2192} 105"),
        !failed
    );
    assert_eq!(
        app.active_tab()
            .paper
            .report_state()
            .snapshot()
            .unwrap()
            .rows
            .len(),
        usize::from(!failed)
    );
    assert_eq!(calls.get(), 1);
    assert_eq!(
        timeline_rebuilds(&app),
        1,
        "a popup Reload leaves one event"
    );
    disable_test_gateway(&mut app, &ctx);
    std::fs::remove_dir_all(directory).ok();
    before_click
}

/// The `feed.timeline.rebuilt` events the trader's own hand left.
fn timeline_rebuilds(app: &QuantickApp) -> usize {
    let access = app.control.control_access.as_ref().unwrap();
    let events = access.journal().read(1, 256, 1 << 20).events;
    let hand = Some(quantick_control::envelope::ActorKind::HumanUi);
    (events.iter())
        .filter(|event| event.kind.as_str() == "feed.timeline.rebuilt")
        .inspect(|event| assert_eq!(event.actor.as_ref().map(|actor| actor.kind), hand))
        .count()
}

#[test]
fn frame_tail_reload_paints_the_close_now_and_the_same_interpreter_mutant_paints_it_late() {
    let canonical = reload_case(false, false);
    let mutant = reload_case(true, false);
    assert_eq!(canonical, mutant, "identical pre-click report geometry");
}

#[test]
fn frame_tail_failed_reset_write_shows_no_saved_row_or_healthy_toast() {
    reload_case(false, true);
}

/// Wiring only: the tab's facts reach the source owner
/// (`quantick_session::tab_core::source`), which decides the refusals and
/// the order. An attached recording refuses both recoveries; once it is gone
/// a reconnect spawns through the injected spawn and attaches.
#[test]
fn frame_tail_recoveries_read_the_tab_facts_and_spawn_through_the_injected_spawn() {
    let (mut app, _commands) = app_with_history(50);
    let dir = crate::scratch::ScratchDir::new("tail-recovery-outcomes");
    crate::shell::play_detached(
        app.active_tab_mut(),
        quantick_feed::replay::test_support::detached_link(recording_at(&dir.join("recording"))),
    );
    let calls = std::cell::Cell::new(0);
    let mut endpoints = Vec::new();
    let mut spawn = |_: &quantick_stores::config::FeedConfig,
                     _: &str,
                     _: &quantick_sources::config::MetaTraderSettings,
                     _| {
        calls.set(calls.get() + 1);
        let (feed, ends) = stub_feed();
        endpoints.push(ends);
        feed
    };
    let (tab, config) = app.active_with_config();
    assert!(!tab.reload_feed_with_spawn(config, &mut spawn));
    assert!(!tab.reconnect_feed_with_spawn(config, &mut spawn));
    assert_eq!(calls.get(), 0, "a recording owns the chart");
    tab.link.replay = None;
    tab.port.detach_recording();
    let generation = tab.link.feed_generation();
    assert!(tab.reconnect_feed_with_spawn(config, &mut spawn));
    assert_eq!(calls.get(), 1);
    assert_ne!(tab.link.feed_generation(), generation, "attached");
}

#[test]
fn a_warm_trades_dock_follows_broker_closes_on_either_tab_with_performance_closed() {
    use quantick_paper::fake_broker::{TradeMode, broker};
    use quantick_workspace::dock::DockTab;

    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(50);
    let (other, _events, _commands2, _book) = test_app();
    let opening = app.runtime.tabs.plan_open();
    app.runtime
        .tabs
        .append(opening, other.runtime.tabs.into_single_runtime());
    let scratch = crate::scratch::ScratchDir::new("warm-broker-dock");
    for tab in app.runtime.tabs.iter_mut() {
        tab.paper.redirect_history_dir(scratch.join("paper"));
        tab.paper.set_symbol("WINZ26");
    }
    app.surfaces
        .dock
        .update(quantick_ui_model::dock::Intent::OpenTab(DockTab::Trades));
    let paint = |app: &mut QuantickApp| {
        frame(
            app,
            &ctx,
            Vec::new(),
            &mut |_, _, _, _| panic!("ledger paint must not spawn"),
            false,
        );
        app.active_tab_mut().paper.land_report();
    };
    for i in [1, 0] {
        app.runtime.tabs.select(i);
        paint(&mut app);
        assert!(
            app.active_tab()
                .paper
                .report_state()
                .saved_rows_loaded()
                .unwrap()
                .is_empty()
        );
    }
    for (writer, expected) in [(0, 1), (1, 2)] {
        let paper = &mut app.runtime.tabs.runtime_mut(writer).paper;
        paper.core_mut().attach_broker(broker(TradeMode::Demo).0);
        paper.seed(&print(0, 100));
        paper.market(quantick_engine::Side::Buy);
        paper.on_trade(&print(1, 100));
        paper.close_position();
        paper.on_trade(&print(2 + writer as u64, 105));
        paint(&mut app);
        assert!(!app.active_tab().paper.report_state().is_open());
        assert_eq!(
            app.active_tab()
                .paper
                .report_state()
                .saved_rows_loaded()
                .unwrap()
                .len(),
            expected
        );
        assert!(
            app.runtime
                .tabs
                .runtime_mut(1)
                .paper
                .report_state()
                .saved_rows_loaded()
                .is_some_and(|rows| rows.is_empty()),
            "invalidating a hidden ledger defers its disk read"
        );
    }
}

#[test]
fn frame_tail_a_closed_report_consumes_the_hint_and_reads_the_saved_close_on_open() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(50);
    let dir = crate::scratch::ScratchDir::new("tail-closed-report");
    let paper = &mut app.active_tab_mut().paper;
    paper.redirect_history_dir(dir.path().to_path_buf());
    paper.seed(&print(0, 100));
    paper.market(quantick_engine::Side::Buy);
    paper.on_trade(&print(1, 100));
    paper.on_trade(&print(2, 105));
    assert!(!paper.report_state().is_open());
    paper.on_timeline_reset();
    quantick_shell_runtime::frame_upkeep::settle_panel(paper);
    assert!(!paper.core_mut().take_journal_changed());
    assert!(paper.report_state().snapshot().is_none());
    let (report, env) = paper.report_parts();
    report.open(&env);
    report.finish_reads(&env);
    let output = frame(
        &mut app,
        &ctx,
        Vec::new(),
        &mut |_, _, _, _| panic!("None action must not spawn"),
        false,
    );
    assert_eq!(
        app.active_tab()
            .paper
            .report_state()
            .snapshot()
            .unwrap()
            .rows
            .len(),
        1
    );
    // The first opening may be a sizing frame; the view itself must already be cut.
    assert!(!output.shapes.is_empty());
}

#[test]
fn frame_tail_none_settles_every_tab_and_preserves_toast_priority() {
    use quantick_chart_interaction::frame_tail_plan::FrameTailPlan;
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(50);
    let (other, _events, _commands2, _book) = test_app();
    let (third, _events3, _commands3, _book3) = test_app();
    let opening = app.runtime.tabs.plan_open();
    app.runtime
        .tabs
        .append(opening, other.runtime.tabs.into_single_runtime());
    let opening = app.runtime.tabs.plan_open();
    app.runtime
        .tabs
        .append(opening, third.runtime.tabs.into_single_runtime());
    // Watching the last tab, so the watched message is not merely the first.
    app.runtime.tabs.select(2);
    app.runtime.tabs.runtime_mut(1).core.symbol = "BACKGROUND".to_owned();
    let run = |app: &mut QuantickApp| {
        let _ = ctx.test_pass(egui::RawInput::default(), |ctx| {
            let mut drawn = Default::default();
            app.surfaces
                .feed_notice
                .update(quantick_ui_model::feed_notice::Intent::InitializeOpen(7));
            super::super::frame_tail::FrameTailOwners {
                tabs: &mut app.runtime.tabs,
                config: &app.config,
                surfaces: &mut app.surfaces,
                drawn: &mut drawn,
            }
            .execute(
                super::super::frame_tail::FrameTailInput {
                    presentation: Some(ctx),
                    now: Instant::now(),
                    tz: app.runtime.tz,
                    notice_action: feed_notice::NoticeAction::None,
                    popup_tab: 7,
                    chip_clicked: false,
                    dismissed: false,
                    drawn: quantick_ui_model::feed_notice::Drawn {
                        chip: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(20.0, 20.0),
                        )),
                        reconnect: None,
                    },
                },
                &mut |_, _, _, _| panic!("None action must not spawn"),
                FrameTailPlan::stages(),
            );
            assert!(drawn.chip.is_some());
            assert_eq!(app.surfaces.feed_notice.model_state.open(), Some(7));
        });
    };
    for (index, tab) in app.runtime.tabs.iter_mut().enumerate() {
        tab.paper.show_toast(format!("message{index}"));
    }
    run(&mut app);
    assert_eq!(app.surfaces.toast.model_state.message(), Some("message2"));
    assert!(
        app.runtime
            .tabs
            .iter_mut()
            .all(|tab| tab.paper.take_toast().is_none())
    );
    app.runtime.tabs.select(0);
    app.runtime
        .tabs
        .runtime_mut(1)
        .paper
        .show_toast("first".to_owned());
    app.runtime
        .tabs
        .runtime_mut(2)
        .paper
        .show_toast("second".to_owned());
    run(&mut app);
    assert_eq!(
        app.surfaces.toast.model_state.message(),
        Some("BACKGROUND \u{00b7} first")
    );
}

#[test]
fn feed_notice_settles_only_for_the_presented_view() {
    use quantick_chart_interaction::frame_tail_plan::FrameTailStage;
    use quantick_ui_model::feed_notice::Intent;
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(50);
    let tab = app.runtime.tabs.active_id();
    app.surfaces.feed_notice.update(Intent::InitializeOpen(tab));
    let chip = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(20.0, 20.0));
    app.chrome.feed_drawn.chip = Some(chip);
    for presented in [false, true] {
        super::super::frame_tail::FrameTailOwners {
            tabs: &mut app.runtime.tabs,
            config: &app.config,
            surfaces: &mut app.surfaces,
            drawn: &mut app.chrome.feed_drawn,
        }
        .execute(
            super::super::frame_tail::FrameTailInput {
                presentation: presented.then_some(&ctx),
                now: Instant::now(),
                tz: app.runtime.tz,
                notice_action: feed_notice::NoticeAction::None,
                popup_tab: tab,
                chip_clicked: false,
                dismissed: true,
                drawn: Default::default(),
            },
            &mut |_, _, _, _| panic!("popup publication must not execute recovery"),
            [FrameTailStage::PublishFeedPopup],
        );
        assert_eq!(
            app.surfaces.feed_notice.model_state.open(),
            (!presented).then_some(tab)
        );
        assert_eq!(app.chrome.feed_drawn.chip, (!presented).then_some(chip));
        assert_eq!(app.chrome_reads().feed_popup_open(), !presented);
    }
}

const OFF_TAPE_TRADE: (i64, i64) = (-20_000, -10_000);

/// Dock another shipped row, the drawing rail, beside the dock on the paper report's slot and
/// have its next paint there ask for `effects`. The rail answers one scroll
/// request with one update, so the request is what arms it.
pub(super) fn arm_rail_on_report_tail(
    app: &mut QuantickApp,
    effects: fn(Vec<quantick_ui_model::tool_rail::Effect>) -> crate::surfaces::SurfaceResponse,
) {
    let slots = &[quantick_ui_model::Slot::FrameTailPaperPanels];
    let mut rail = crate::surfaces::Adapter::<quantick_ui_model::tool_rail::Model, _>::new(
        crate::surfaces::toolrail::View::default(),
        effects,
    )
    .in_slots(slots);
    rail.update(quantick_ui_model::tool_rail::Intent::RequestScroll(1.0));
    app.surfaces.toolrail = rail;
}

fn rail_is_armed(app: &QuantickApp) -> bool {
    let rail = &app.surfaces.toolrail.model_state;
    rail.requested_scroll.is_some()
}

/// Ask the paper host for a trade the flow chart's bars do not reach.
pub(super) fn ask_off_tape_trade(
    _: Vec<quantick_ui_model::tool_rail::Effect>,
) -> crate::surfaces::SurfaceResponse {
    crate::surfaces::dock::paper_effects(crate::surfaces::PaperPanelEffects {
        navigate_to_trade: Some(OFF_TAPE_TRADE),
        ..Default::default()
    })
}

#[test]
fn paper_tail_registered_second_row_settles_after_borrow_before_next_stage() {
    use quantick_chart_interaction::frame_tail_plan::FrameTailStage::*;
    const REFUSAL: &str =
        "This trade is outside the bars on the flow chart - nothing to centre on.";
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(50);
    let (other, _events, _commands2, _book) = test_app();
    let opening = app.runtime.tabs.plan_open();
    app.runtime
        .tabs
        .append(opening, other.runtime.tabs.into_single_runtime());
    app.runtime.tabs.select(0);
    app.presentation.context = Some(ctx.clone());
    app.surfaces.dock.restore(false, None);
    assert!(!app.active_tab().paper.report_state().is_open());
    app.runtime
        .tabs
        .runtime_mut(1)
        .paper
        .show_toast("background untouched".to_owned());
    arm_rail_on_report_tail(&mut app, ask_off_tape_trade);
    let _ = ctx.test_pass(egui::RawInput::default(), |ctx| {
        assert!(app.run_report_tail_test(ctx, [DrawPaperReport]).is_empty());
    });
    assert!(!rail_is_armed(&app), "the row painted");
    assert_eq!(
        app.active_tab_mut().paper.take_toast().as_deref(),
        Some(REFUSAL)
    );
    assert!(
        app.active_tab_mut().paper.take_toast().is_none(),
        "the supported request settles once"
    );
    assert_eq!(
        app.runtime
            .tabs
            .runtime_mut(1)
            .paper
            .take_toast()
            .as_deref(),
        Some("background untouched")
    );
    let _ = ctx.test_pass(egui::RawInput::default(), |ctx| {
        assert!(app.run_report_tail_test(ctx, [DrawPaperReport]).is_empty());
    });
    assert!(
        app.active_tab_mut().paper.take_toast().is_none(),
        "unarmed row stays quiet"
    );

    // In the actual production order the refusal waits for the existing later
    // settlement. A reordered test iterator proves settlement precedes its next item.
    arm_rail_on_report_tail(&mut app, ask_off_tape_trade);
    let _ = ctx.test_pass(egui::RawInput::default(), |ctx| {
        assert!(
            app.run_report_tail_test(ctx, [SettlePaperPanels, DrawPaperReport])
                .is_empty()
        );
    });
    assert_ne!(app.surfaces.toast.model_state.message(), Some(REFUSAL));
    assert_eq!(
        app.active_tab_mut().paper.take_toast().as_deref(),
        Some(REFUSAL)
    );
    arm_rail_on_report_tail(&mut app, ask_off_tape_trade);
    let _ = ctx.test_pass(egui::RawInput::default(), |ctx| {
        assert!(
            app.run_report_tail_test(ctx, [DrawPaperReport, SettlePaperPanels])
                .is_empty()
        );
    });
    assert_eq!(
        app.surfaces.toast.model_state.message(),
        Some(REFUSAL),
        "the next stage sees host settlement"
    );
    assert!(app.active_tab_mut().paper.take_toast().is_none());

    arm_rail_on_report_tail(&mut app, ask_off_tape_trade);
    app.presentation
        .rebind(
            &app.runtime,
            egui::ViewportId::from_hash_of("paper-tail-elsewhere"),
        )
        .unwrap();
    let _ = ctx.test_pass(egui::RawInput::default(), |ctx| {
        assert!(app.run_report_tail_test(ctx, [DrawPaperReport]).is_empty());
    });
    assert!(
        rail_is_armed(&app),
        "presentation absence never consumes input"
    );
    assert!(app.active_tab_mut().paper.take_toast().is_none());
}

#[test]
fn paper_tail_unsupported_mixed_output_preserves_the_complete_response() {
    use crate::surfaces::replay_browser::ReplayBrowserExt as _;
    use crate::surfaces::{PaperPanelEffects, SurfaceResponse};
    use quantick_chart_interaction::frame_tail_plan::FrameTailStage::DrawPaperReport;
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(50);
    app.presentation.context = Some(ctx.clone());
    app.active_tab_mut()
        .paper
        .show_toast("report refusal".to_owned());
    arm_rail_on_report_tail(&mut app, |asked| {
        let mut response = ask_off_tape_trade(asked);
        response
            .model_effects
            .push(crate::surfaces::HostEffect::Toast(
                quantick_ui_model::toast::Effects {
                    undo_drawing: vec![(0, Default::default())],
                },
            ));
        response
    });
    let mut retained = Vec::new();
    let _ = ctx.test_pass(egui::RawInput::default(), |ctx| {
        retained = app.run_report_tail_test(ctx, [DrawPaperReport]);
    });
    let expected = SurfaceResponse {
        model_effects: vec![
            crate::surfaces::HostEffect::PaperPanel(PaperPanelEffects {
                navigate_to_trade: Some(OFF_TAPE_TRADE),
                ..Default::default()
            }),
            crate::surfaces::HostEffect::Toast(quantick_ui_model::toast::Effects {
                undo_drawing: vec![(0, Default::default())],
            }),
        ],
    };
    assert_eq!(retained, vec![expected]);
    assert!(
        !rail_is_armed(&app),
        "direct model mutation is retained, not rolled back"
    );
    assert_eq!(
        app.active_tab_mut().paper.take_toast().as_deref(),
        Some("report refusal"),
        "unsupported output cannot overwrite the report toast"
    );
    assert!(!app.surfaces.replay_browser.browser_is_open());
    let response = SurfaceResponse {
        model_effects: vec![
            crate::surfaces::HostEffect::PaperPanel(PaperPanelEffects {
                open_replay_browser: true,
                navigate_to_trade: Some(OFF_TAPE_TRADE),
                ..Default::default()
            }),
            crate::surfaces::HostEffect::Toast(quantick_ui_model::toast::Effects {
                undo_drawing: vec![(0, Default::default())],
            }),
        ],
    };
    let retained = frame_calls::settle_paper_response_test(&mut app, response).unwrap_err();
    assert!(retained.undo_drawing());
    let paper = retained.paper_panel().unwrap();
    assert!(paper.open_replay_browser);
    assert_eq!(paper.navigate_to_trade, Some(OFF_TAPE_TRADE));
    assert!(
        !app.surfaces.replay_browser.browser_is_open(),
        "validation precedes the prefix too"
    );
    assert!(app.active_tab_mut().paper.take_toast().is_none());
}
