use super::*;
use quantick_control_handlers::chart::tab_pane::viewport_snapshot;

/// Under Dark and Light the strip, the active tab, its feed mark and the
/// wordmark paint that theme's tokens: none is a fixed Dark constant.
#[test]
fn the_strip_and_its_tabs_paint_each_themes_tokens() {
    use quantick_appearance::{ResolvedTheme, Token, tab_strip::feed_token};
    let mut strips = Vec::new();
    for source in [quantick_appearance::DARK, quantick_appearance::LIGHT] {
        let (mut app, _, _, _) = test_app();
        let ctx = egui::Context::default();
        app.runtime
            .appearance
            .apply_candidate(source, false)
            .unwrap();
        frame(&mut app, &ctx);
        let output = frame(&mut app, &ctx);
        let palette = crate::theme::get(&ctx);
        let theme = ResolvedTheme::parse(source).unwrap();
        for token in [Token::TabStrip, Token::Brand, Token::ReplayInk] {
            assert_eq!(
                palette.color(token).to_array(),
                theme.color(token).to_array()
            );
        }
        let shapes = flat_shapes(&output);
        let rects: Vec<_> = (shapes.iter())
            .filter_map(|shape| match shape {
                egui::Shape::Rect(shape) => Some(shape),
                _ => None,
            })
            .collect();
        let inks = theme.title_strip();
        let ink = |token: Token| {
            let [r, g, b, a] = inks.color(token).to_array();
            egui::Color32::from_rgba_premultiplied(r, g, b, a)
        };
        let strip = rects
            .iter()
            .find(|shape| shape.rect.min == egui::Pos2::ZERO);
        assert_eq!(
            strip.map(|shape| shape.fill),
            Some(ink(Token::TabStrip)),
            "{}",
            theme.name
        );
        strips.push(ink(Token::TabStrip));
        assert_eq!(
            wordmark_colors(&output),
            (ink(Token::TextPrimary), ink(Token::Brand)),
            "{}",
            theme.name
        );
        let chip = chip_rect(&app, 0);
        let band = rects.iter().find(|shape| shape.rect.min == chip.min);
        let band = band.expect("the active tab wears its band");
        assert_eq!(band.fill, ink(Token::TabBand), "{}", theme.name);
        let below = chip.min + egui::vec2(0.0, 2.0);
        let sheet = rects.iter().find(|shape| shape.rect.min == below);
        let sheet = sheet.expect("the active tab wears the toolbar sheet");
        let face = *palette.get(Token::ToolbarSheet);
        assert_eq!(sheet.fill, face, "{}", theme.name);
        // No rule along the strip's floor: the active tab joins the toolbar.
        let floor = output.shapes.iter().any(|clipped| match &clipped.shape {
            egui::Shape::LineSegment { points, stroke } => {
                let [a, b] = points.map(|point| point.y);
                let seen = stroke.width > 0.0 && !stroke.is_empty();
                let spans = (points[0].x..=points[1].x).contains(&chip.center().x);
                seen && a == b && (a - chip.bottom()).abs() <= 1.0 && spans
            }
            _ => false,
        });
        assert!(!floor, "{}: an edge under the active tab", theme.name);
        let active = [app.runtime.tabs.active_index()];
        let market = (&app.runtime, &app.config);
        let feed = crate::app::title_bar::chips_of(market, &active, &theme)[0].feed;
        let ink = palette.color(feed_token(quantick_ui_model::chrome_tab_strip::feed_mark(
            feed,
        )));
        let marked = output.shapes.iter().any(|clipped| match &clipped.shape {
            egui::Shape::Circle(circle) => {
                chip.contains(circle.center) && (circle.fill == ink || circle.stroke.color == ink)
            }
            egui::Shape::Path(path) => chip.contains(path.points[0]) && path.fill == ink,
            _ => false,
        });
        assert!(marked, "{}: the {feed:?} mark in its token", theme.name);
    }
    assert_ne!(strips[0], strips[1], "Light has its own strip");
}

#[test]
fn exactly_one_tab_is_active_and_a_chip_click_returns_to_it() {
    let (mut app, _, _, _) = test_app();
    let ctx = egui::Context::default();
    let _second = two_tabs(&mut app, &ctx);
    let selected = |app: &QuantickApp| {
        let scene = observer_scene(app);
        scene_control_ids(&scene)
            .into_iter()
            .filter(|id| id.starts_with("tab_strip.tab.") || id == "tab_strip.home")
            .filter(|id| scene_control(&scene, id)["selected"] == true)
            .collect::<Vec<_>>()
    };
    let active = app.runtime.tabs.active_id();
    assert_eq!(selected(&app), [format!("tab_strip.tab.{active}")]);

    let at = home_rect(&app).center();
    click_sized(&mut app, &ctx, WINDOW, at);
    frame(&mut app, &ctx);
    assert_eq!(selected(&app), ["tab_strip.home"]);

    // The chip of the market behind Home: selected underneath, yet it must
    // answer a click.
    let index = app.runtime.tabs.active_index();
    let at = chip_rect(&app, index).center();
    click_sized(&mut app, &ctx, WINDOW, at);
    assert!(!on_home(&app));
    assert_eq!(app.runtime.tabs.active_id(), active);
    frame(&mut app, &ctx);
    assert_eq!(selected(&app), [format!("tab_strip.tab.{active}")]);

    let at = home_rect(&app).center();
    click_sized(&mut app, &ctx, WINDOW, at);
    frame(&mut app, &ctx);
    let at = chip_rect(&app, 0).center();
    click_sized(&mut app, &ctx, WINDOW, at);
    assert!(!on_home(&app));
    assert_eq!(app.runtime.tabs.active_index(), 0, "another chip works too");
}

#[test]
fn closing_a_market_chip_from_home_stays_on_home() {
    let (mut app, _, _, _) = test_app();
    let ctx = egui::Context::default();
    let _second = two_tabs(&mut app, &ctx);
    show_home(app.as_window()).unwrap();
    frame(&mut app, &ctx);
    let active = app.runtime.tabs.active_index();
    app.apply_tab_action(TabAction::Close(active));
    frame(&mut app, &ctx);
    assert_eq!(app.runtime.tabs.len(), 1);
    assert!(on_home(&app));
}

#[test]
fn opening_a_market_or_a_new_route_leaves_home_and_the_picker_opens_from_the_page() {
    let (mut app, _, _, _) = test_app();
    let ctx = egui::Context::default();
    frame(&mut app, &ctx);
    show_home(app.as_window()).unwrap();
    let output = frame(&mut app, &ctx);
    let open = painted_text_center(&output, "Open a market").expect("the page offers a market");
    assert!(painted_text_center(&output, "Market Shelf not built yet").is_some());
    run_sized_frame(
        &mut app,
        &ctx,
        WINDOW,
        vec![egui::Event::PointerMoved(open), pointer_button(open, true)],
    );
    run_sized_frame(
        &mut app,
        &ctx,
        WINDOW,
        vec![egui::Event::PointerMoved(open), pointer_button(open, false)],
    );
    assert!(app.surfaces.market_palette.model_state.is_open());
    frame(&mut app, &ctx);
    let query = egui::Id::unique("market_palette").with("query");
    assert!(
        egui::TextEdit::load_state(&ctx, query).is_some(),
        "the earlier overlay stage paints the query on the following frame"
    );
    assert!(on_home(&app), "the picker alone does not leave Home");

    press(&mut app, &ctx, egui::Key::Escape, egui::Modifiers::NONE);
    assert!(!app.surfaces.market_palette.model_state.is_open());
    assert!(on_home(&app), "cancelling the picker keeps Home visible");
    click_sized(&mut app, &ctx, WINDOW, open);
    assert!(
        app.surfaces.market_palette.model_state.is_open(),
        "the page can reopen it"
    );

    let _second = open_second_tab(&mut app, &ctx, "ETHUSDT");
    frame(&mut app, &ctx);
    assert!(!on_home(&app), "a new market comes forward");
}

#[test]
fn home_runs_feeds_stands_chart_keys_down_and_restores_the_same_canvas() {
    let (mut app, events, _, _) = test_app();
    let ctx = egui::Context::default();
    app.active_tab_mut().set_layout(CanvasLayout::TimeAndFlow);
    app.active_tab_mut().canvas.split_fraction = 0.35;
    frame(&mut app, &ctx);
    frame(&mut app, &ctx);
    let width = app.active_tab().last_canvas_width();
    let layout = app.active_tab().canvas.layout;
    let live = app.active_tab().link.live_trades;

    show_home(app.as_window()).unwrap();
    for index in 1..=3 {
        events.try_send(FeedEvent::Live(trade(index))).unwrap();
        frame(&mut app, &ctx);
    }
    assert_eq!(
        app.active_tab().link.live_trades,
        live + 3,
        "the feed keeps draining"
    );

    // Keys that would change or trade an unseen chart stand down.
    press(&mut app, &ctx, egui::Key::B, egui::Modifiers::SHIFT);
    assert!(app.active_tab().paper.is_flat(), "no order from Home");
    press(&mut app, &ctx, egui::Key::Num3, CTRL_SHIFT);
    frame(&mut app, &ctx);
    assert_eq!(app.active_tab().canvas.layout, layout);

    // The scene lists no pane, the cursor resolves to none, and a viewport
    // read says the geometry is unavailable.
    let scene = observer_scene(&app);
    assert_eq!(scene["active_surface"], "home");
    assert!(scene["focused_pane_id"].is_null());
    let ids = scene_control_ids(&scene);
    assert!(!ids.iter().any(|id| id.starts_with("pane.")), "{ids:?}");
    assert!(ids.iter().any(|id| id == "tab_strip.home"));
    let tab = app.active_tab();
    assert!(!viewport_snapshot(&tab.flow_pane).geometry_available);
    assert_eq!(tab.canvas.split_fraction, 0.35, "Home writes no split");
    assert_eq!(tab.last_canvas_width(), width, "nor a canvas size");

    press(&mut app, &ctx, egui::Key::Tab, egui::Modifiers::CTRL);
    frame(&mut app, &ctx);
    let tab = app.active_tab();
    assert_eq!(tab.canvas.split_fraction, 0.35);
    assert_eq!(
        tab.last_canvas_width(),
        width,
        "the canvas comes back at its size"
    );
    assert!(tab.flow_pane.frame.chart_area.is_some(), "and paints again");
    let scene = observer_scene(&app);
    assert_eq!(scene["active_surface"], "market");
    let flow = format!("pane.{}.canvas", app.active_tab().flow_pane.id);
    assert!(scene_control_ids(&scene).contains(&flow));
}

#[test]
fn home_draws_no_toolbar_and_the_canvas_returns_at_its_full_size() {
    let (mut app, _, _, _) = test_app();
    let ctx = egui::Context::default();
    frame(&mut app, &ctx);
    let output = frame(&mut app, &ctx);
    let buy = app.active_tab().paper.trade_bar("").buy.face;
    assert!(painted_text_center(&output, &buy).is_some(), "on a market");
    let area = app.active_tab().flow_pane.frame.chart_area;
    assert!(area.is_some());

    app.surfaces
        .canvas_popovers
        .update(quantick_ui_model::canvas_popovers::Intent::SetLayoutOpen(
            true,
        ));
    show_home(app.as_window()).unwrap();
    for _ in 0..3 {
        let output = frame(&mut app, &ctx);
        assert!(painted_text_center(&output, &buy).is_none(), "on Home");
    }
    assert!(
        !app.surfaces
            .canvas_popovers
            .model_state
            .projection()
            .layout_open,
        "the picker went with it"
    );
    assert!(app.active_tab().paper.is_flat());

    app.chrome.title_bar.surface.show_market();
    let output = frame(&mut app, &ctx);
    assert!(painted_text_center(&output, &buy).is_some(), "and back");
    assert_eq!(
        app.active_tab().flow_pane.frame.chart_area,
        area,
        "the first frame back is the size the canvas left at"
    );
}

/// The dock's ticket trades the active market, so it cannot stay reachable
/// while Home hides that market; it comes back with the market.
#[test]
fn home_draws_no_dock_so_its_ticket_cannot_trade_the_hidden_market() {
    let (mut app, _, _, _) = test_app();
    let ctx = egui::Context::default();
    let title = crate::dock::DockTab::Trading.title();
    app.surfaces.dock.open_tab(crate::dock::DockTab::Trading);
    frame(&mut app, &ctx);
    let output = frame(&mut app, &ctx);
    assert!(painted_text_center(&output, title).is_some(), "on a market");

    show_home(app.as_window()).unwrap();
    for _ in 0..2 {
        let output = frame(&mut app, &ctx);
        assert!(painted_text_center(&output, title).is_none(), "on Home");
    }
    assert!(app.surfaces.dock.visible(), "hidden with Home, not closed");

    app.chrome.title_bar.surface.show_market();
    let output = frame(&mut app, &ctx);
    assert!(painted_text_center(&output, title).is_some(), "and back");
}

/// The toolbar used to refresh the chip label; without it a source change must
/// still reach the strip and take Home down.
#[test]
fn a_source_change_behind_home_still_relabels_the_chip_and_leaves_home() {
    let (mut app, _, _, _) = test_app();
    let ctx = egui::Context::default();
    frame(&mut app, &ctx);
    show_home(app.as_window()).unwrap();
    frame(&mut app, &ctx);
    let before = app.active_tab().core.chip_label().to_owned();

    app.active_tab_mut().core.symbol = "ETHUSDT".to_owned();
    frame(&mut app, &ctx);
    frame(&mut app, &ctx);
    assert_ne!(app.active_tab().core.chip_label(), before);
    assert!(!on_home(&app));
}
