use super::*;

#[test]
fn the_wordmark_and_the_q_never_dim_at_rest_on_hover_focus_or_home() {
    let (mut app, _, _, _) = test_app();
    let ctx = egui::Context::default();
    frame(&mut app, &ctx);
    let far = egui::pos2(1000.0, 400.0);
    let at = home_rect(&app).center();
    let moved = |app: &mut QuantickApp, to| {
        let event = egui::Event::PointerMoved(to);
        run_frame_sized(app, &ctx, WINDOW, vec![event], egui::Modifiers::NONE)
    };
    let idle = moved(&mut app, far);
    let hovered = moved(&mut app, at);
    moved(&mut app, far);
    let home = home_widget(&ctx, home_rect(&app));
    ctx.memory_mut(|memory| memory.request_focus(home));
    let focused = moved(&mut app, far);
    assert!(ctx.memory(|memory| memory.has_focus(home)), "a real focus");
    assert!(!on_home(&app), "focus alone does not go Home");
    ctx.memory_mut(|memory| memory.surrender_focus(memory.focused().unwrap()));
    click_sized(&mut app, &ctx, WINDOW, at);
    moved(&mut app, far);
    let active = moved(&mut app, far);
    assert!(on_home(&app));
    let states = [
        (&idle, "idle"),
        (&hovered, "hovered"),
        (&focused, "focused"),
    ];
    for (output, state) in states.into_iter().chain([(&active, "active")]) {
        assert_plain_q(output, state);
    }
    let palette = crate::theme::get(&ctx);
    let wordmark = (palette.text_primary(), palette.brand());
    for (output, state) in states.into_iter().chain([(&active, "active")]) {
        assert_eq!(wordmark_colors(output), wordmark, "{state}");
    }
}

/// An inactive market tab's text lights whenever its sheet does: the × hovered
/// or the tab focused from the keyboard, not only the body under the pointer.
#[test]
fn a_market_tabs_text_lights_whenever_its_sheet_does() {
    let (mut app, _, _, _) = test_app();
    let ctx = egui::Context::default();
    let _second = two_tabs(&mut app, &ctx);
    assert_ne!(app.runtime.tabs.active_index(), 0, "chip 0 is inactive");
    let moved = |app: &mut QuantickApp, to| {
        let event = egui::Event::PointerMoved(to);
        run_frame_sized(app, &ctx, WINDOW, vec![event], egui::Modifiers::NONE)
    };
    let label = app.runtime.tabs[0].core.chip_label().to_owned();
    let symbol = quantick_workspace::arrangement::strip::chip_parts(&label).0;
    let ink = |output: &egui::FullOutput| painted_text(output, symbol).fallback_color;
    let palette = crate::theme::get(&ctx);
    let far = egui::pos2(1000.0, 400.0);
    assert_eq!(ink(&moved(&mut app, far)), palette.text_muted(), "at rest");
    let close = app.chrome.title_bar.strip.close[0].center();
    assert_eq!(ink(&moved(&mut app, close)), palette.text_primary(), "×");
    moved(&mut app, far);
    let body = home_widget(&ctx, chip_rect(&app, 0));
    ctx.memory_mut(|memory| memory.request_focus(body));
    let focused = moved(&mut app, far);
    assert!(ctx.memory(|memory| memory.has_focus(body)), "a real focus");
    assert_eq!(ink(&focused), palette.text_primary(), "focused");
}

/// Painting skips a logo that does not decode, so every bundled one must.
#[test]
fn every_bundled_logo_decodes() {
    use crate::surfaces::home::{Logo, logo_image};
    for logo in [Logo::Plated, Logo::Q] {
        assert!(logo_image(logo).is_some(), "{logo:?} decodes");
    }
}

/// The Q's light half is premultiplied in sRGB, as the design's browser does,
/// not in egui's linear light, which paints its 0.647 alpha near 0.84.
#[test]
fn the_q_texture_is_premultiplied_in_srgb() {
    let image = crate::surfaces::home::logo_image(crate::surfaces::home::Logo::Q).unwrap();
    let png = include_bytes!("../../../../assets/logo-q.png");
    let source = eframe::icon_data::from_png_bytes(png).unwrap();
    let light = source.rgba.as_chunks::<4>().0.iter().position(|texel| {
        let [r, g, b, a] = texel.map(i32::from);
        (r - 0xE6).abs() <= 1 && (g - 0xEE).abs() <= 1 && (b - 0xF6).abs() <= 1 && a == 165
    });
    let index = light.expect("the left half's #E6EEF6 at 0.647");
    assert!(index % 256 < 128, "a texel of the left half");
    let got = image.pixels()[index].to_array().map(i32::from);
    for (got, want) in got.into_iter().zip([149, 154, 159, 165]) {
        assert!(
            (got - want).abs() <= 1,
            "{got} for {want}: {:?}",
            image.pixels()[index]
        );
    }
}

#[test]
fn the_home_tab_has_no_shape_and_glows_while_shown_and_half_on_hover() {
    use quantick_appearance::Token;
    let (mut app, _, _, _) = test_app();
    let ctx = egui::Context::default();
    let _second = two_tabs(&mut app, &ctx);
    let far = egui::pos2(1000.0, 400.0);
    let moved = |app: &mut QuantickApp, to| {
        let event = egui::Event::PointerMoved(to);
        run_frame_sized(app, &ctx, WINDOW, vec![event], egui::Modifiers::NONE)
    };
    let home = home_rect(&app);
    assert_ne!(
        app.runtime.tabs.active_index(),
        0,
        "the first chip is inactive"
    );
    let glow = *crate::theme::get(&ctx).get(Token::HomeGlow);
    let idle = moved(&mut app, far);
    assert_eq!(surface_fill(&idle, home), None, "idle: no shape");
    assert_eq!(glow_peak(&idle, home), None, "idle: no glow");
    let hovered = moved(&mut app, home.center());
    assert_eq!(surface_fill(&hovered, home), None, "hovered: no shape");
    let half = glow.gamma_multiply(quantick_appearance::tab_strip::HOME_GLOW_HOVER);
    assert_eq!(
        glow_peak(&hovered, home),
        Some(half),
        "hovered: half the glow"
    );
    click_sized(&mut app, &ctx, WINDOW, home.center());
    let active = moved(&mut app, far);
    assert!(on_home(&app));
    assert_eq!(surface_fill(&active, home), None, "active: no shape");
    assert_eq!(
        glow_peak(&active, home),
        Some(glow),
        "active: the full glow"
    );
    // The glow sits under the Q, its peak at the Q's centre.
    let q = logo_mesh(&active).calc_bounds();
    let centre = glow_mesh(&active, home).expect("glow").vertices[0].pos;
    let offset = egui::Vec2::from(quantick_appearance::tab_strip::HOME_GLOW_OFFSET_PT);
    let want = q.center() + offset;
    assert!((centre - want).length() < 1e-3, "{centre:?} vs {want:?}");
    let order = |want: &dyn Fn(&egui::Mesh) -> bool| {
        flat_shapes(&active)
            .iter()
            .position(|shape| matches!(shape, egui::Shape::Mesh(mesh) if want(mesh)))
    };
    let glow_at = order(&|mesh| mesh.texture_id == egui::TextureId::default());
    let logo_at = order(&|mesh| mesh.texture_id != egui::TextureId::default());
    assert!(glow_at < logo_at, "the glow is drawn first");
}

#[test]
fn the_q_is_the_first_letter_9_px_in_2_px_before_uantick_and_14_px_after() {
    use crate::tabstrip::{
        HOME_LOGO_GAP_PX, HOME_MIN_WIDTH_PX, HOME_PADDING_LEFT_PX, HOME_PADDING_RIGHT_PX,
        STRIP_EDGE_PX,
    };
    let constants = (STRIP_EDGE_PX, HOME_PADDING_LEFT_PX, HOME_LOGO_GAP_PX);
    assert_eq!(constants, (10.0, 9.0, 2.0));
    assert_eq!(
        (HOME_PADDING_RIGHT_PX, HOME_MIN_WIDTH_PX),
        (14.0, 9.0 + 22.0 + 9.0)
    );
    let (mut app, _, _, _) = test_app();
    let ctx = egui::Context::default();
    frame(&mut app, &ctx);
    let output = frame(&mut app, &ctx);
    let home = home_rect(&app);
    let q = logo_mesh(&output).calc_bounds();
    let (uan, tick) = (painted_text(&output, "uan"), painted_text(&output, "tick"));
    let near = |got: f32, want: f32, what: &str| {
        assert!((got - want).abs() < 0.01, "{what}: {got} for {want}");
    };
    near(home.left(), STRIP_EDGE_PX, "window edge to tab");
    near(q.width(), 22.0, "the Q's box, square");
    near(q.height(), 22.0, "the Q's box, square");
    near(q.left() - home.left(), 9.0, "tab to Q");
    near(q.top() - home.top(), 4.0, "centred in the 30 px tab");
    near(uan.pos.x - q.right(), 2.0, "Q to text");
    near(tick.pos.x, uan.pos.x + uan.galley.size().x, "one word");
    near(
        home.right() - (tick.pos.x + tick.galley.size().x),
        14.0,
        "after the text",
    );

    // One baseline, where CSS centring Hack's 15 px line box puts it.
    let baseline =
        |text: &egui::epaint::TextShape| text.pos.y + text.galley.rows[0].glyphs[0].pos.y;
    let below = baseline(uan) - home.top();
    assert!(
        (below - 20.3).abs() < 0.5,
        "baseline {below} px below the tab top"
    );
    near(baseline(tick), baseline(uan), "both halves");
    for text in [uan, tick] {
        let format = &text.galley.job.sections[0].format;
        assert_eq!(
            format.font_id,
            egui::FontId::monospace(15.0),
            "Hack, egui's own"
        );
        near(format.extra_letter_spacing, -0.3, "-0.02 em");
    }
}

/// Squeezed tabs fit nine markets at 1400 beside the label; twenty-four at
/// the last squeeze still overflow it.
#[test]
fn a_full_strip_at_1400_leaves_only_the_logo_and_few_bring_the_label_back() {
    let (mut app, _, _, _) = test_app();
    let ctx = egui::Context::default();
    frame(&mut app, &ctx);
    let labelled = home_rect(&app).width();
    let output = frame(&mut app, &ctx);
    assert!(painted_text_center(&output, "uan").is_some());
    assert!(labelled > crate::tabstrip::HOME_MIN_WIDTH_PX);

    let mut ends = Vec::new();
    for symbol in ["ETHUSDT"; 8] {
        ends.push(open_second_tab(&mut app, &ctx, symbol));
    }
    frame(&mut app, &ctx);
    let squeezed = frame(&mut app, &ctx);
    assert!(
        painted_text_center(&squeezed, "uan").is_some(),
        "nine squeezed tabs fit"
    );
    assert!(app.chrome.title_bar.strip.overflow.is_none());
    for symbol in ["ETHUSDT"; 15] {
        ends.push(open_second_tab(&mut app, &ctx, symbol));
    }
    assert_eq!(app.runtime.tabs.len(), 24);
    let output = frame(&mut app, &ctx);
    let output_again = frame(&mut app, &ctx);
    assert_eq!(home_rect(&app).width(), crate::tabstrip::HOME_MIN_WIDTH_PX);
    let q = logo_mesh(&output).calc_bounds();
    assert!(
        (q.center().x - home_rect(&app).center().x).abs() < 0.01,
        "the Q alone, centred"
    );
    assert_plain_q(&output, "logo only");
    assert!(painted_text_center(&output, "uan").is_none());
    assert!(painted_text_center(&output_again, "uan").is_none());
    assert!(app.chrome.title_bar.strip.overflow.is_some());

    // Still the same command, centred, and it closes nothing.
    let at = home_rect(&app).center();
    click_sized(&mut app, &ctx, WINDOW, at);
    assert!(on_home(&app));
    assert_eq!(app.runtime.tabs.len(), 24);
    app.chrome.title_bar.surface.show_market();

    // Closing markets, and a wider window, recompute it.
    run_frame_sized(
        &mut app,
        &ctx,
        egui::vec2(2400.0, 760.0),
        Vec::new(),
        egui::Modifiers::NONE,
    );
    assert!(home_rect(&app).width() > crate::tabstrip::HOME_MIN_WIDTH_PX);
    frame(&mut app, &ctx);
    while app.runtime.tabs.len() > 2 {
        app.apply_tab_action(TabAction::Close(0));
    }
    frame(&mut app, &ctx);
    let output = frame(&mut app, &ctx);
    assert_eq!(home_rect(&app).width(), labelled);
    assert!(painted_text_center(&output, "uan").is_some());
}

#[test]
fn only_the_active_market_shows_its_close_mark_at_rest() {
    let (mut app, _, _, _) = test_app();
    let ctx = egui::Context::default();
    let far = egui::Event::PointerMoved(egui::pos2(1000.0, 400.0));
    let at_rest = |app: &mut QuantickApp| {
        let output = run_frame_sized(app, &ctx, WINDOW, vec![far.clone()], egui::Modifiers::NONE);
        count_painted(&output, "\u{00d7}")
    };
    frame(&mut app, &ctx);
    assert_eq!(at_rest(&mut app), 1, "the last market, active, shows it");
    show_home(app.as_window()).unwrap();
    assert_eq!(at_rest(&mut app), 0, "no market is active on Home");
    app.chrome.title_bar.surface.show_market();

    let _second = two_tabs(&mut app, &ctx);
    assert_eq!(
        at_rest(&mut app),
        1,
        "an inactive chip waits for the pointer"
    );
    let inactive = chip_rect(&app, 0).center();
    let hovered = run_frame_sized(
        &mut app,
        &ctx,
        WINDOW,
        vec![egui::Event::PointerMoved(inactive)],
        egui::Modifiers::NONE,
    );
    assert_eq!(count_painted(&hovered, "\u{00d7}"), 2);
}

#[test]
fn a_narrow_strip_gives_the_label_room_to_the_market_chip() {
    let (mut app, _, _, _) = test_app();
    let ctx = egui::Context::default();
    let at = |width: f32| egui::vec2(width, 760.0);
    let sized = |app: &mut QuantickApp, size: egui::Vec2| {
        run_frame_sized(app, &ctx, size, Vec::new(), egui::Modifiers::NONE)
    };
    sized(&mut app, at(400.0));
    let output = sized(&mut app, at(400.0));
    assert!(painted_text_center(&output, "uan").is_none());
    assert!(
        chip_rect(&app, 0).width() >= 90.0,
        "the lone chip keeps room for its symbol: {:?}",
        chip_rect(&app, 0)
    );
    assert!(app.chrome.title_bar.strip.overflow.is_none());
    let narrow = at(300.0);
    let sized = |app: &mut QuantickApp| sized(app, narrow);

    let _second = open_second_tab(&mut app, &ctx, "ETHUSDT");
    sized(&mut app);
    let output = sized(&mut app);
    assert!(painted_text_center(&output, "uan").is_none());
    assert_eq!(
        home_rect(&app).width(),
        crate::tabstrip::CHIP_HEIGHT,
        "a compact strip drops the margins around the logo"
    );
    assert!(app.chrome.title_bar.strip.overflow.is_some());
}

/// Across the width where two chips stop fitting, the label and the overflow
/// menu trade places in the same step.
#[test]
fn the_overflow_menu_and_the_labelled_home_never_show_together_or_both_go() {
    let (mut app, _, _, _) = test_app();
    let ctx = egui::Context::default();
    let _second = two_tabs(&mut app, &ctx);
    for width in (600..1100).step_by(10) {
        let size = egui::vec2(width as f32, 760.0);
        run_frame_sized(&mut app, &ctx, size, Vec::new(), egui::Modifiers::NONE);
        let output = run_frame_sized(&mut app, &ctx, size, Vec::new(), egui::Modifiers::NONE);
        let labelled = painted_text_center(&output, "uan").is_some();
        let overflow = app.chrome.title_bar.strip.overflow.is_some();
        assert_ne!(labelled, overflow, "at {width} px");
    }
}

#[test]
fn the_logo_is_its_own_q_only_scaled_or_plate_dropped_on_whole_pixels_at_every_zoom() {
    for zoom in [1.0, 1.5, 2.0] {
        let (mut app, _, _, _) = test_app();
        let ctx = egui::Context::default();
        ctx.set_zoom_factor(zoom);
        frame(&mut app, &ctx);
        let output = frame(&mut app, &ctx);
        let texture = output
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() => {
                    Some(mesh.texture_id)
                }
                _ => None,
            })
            .expect("the logo is painted");
        let manager = ctx.tex_manager();
        let manager = manager.read();
        let size = manager
            .meta(texture)
            .expect("the logo is loaded")
            .resolution;
        assert_eq!(size, [256, 256], "assets/logo-q.png at {zoom}x");
        assert_plain_q(&output, &format!("{zoom}x"));
        let ppp = ctx.pixels_per_point();
        for vertex in &logo_mesh(&output).vertices {
            let physical = vertex.pos.to_vec2() * ppp;
            let whole = (physical - physical.round()).length() < 1e-3;
            assert!(whole, "{zoom}x: the Q at {physical:?} physical px");
        }
    }
}

/// Light paints Dark's own Q, from the same raster, in the same box, beside
/// a wordmark in the same place, at every scale.
#[test]
fn light_paints_darks_exact_q() {
    for ppp in [1.0, 1.25, 1.5, 2.0] {
        let dark = home_strip(quantick_appearance::DARK, ppp);
        let light = home_strip(quantick_appearance::LIGHT, ppp);
        assert_eq!(dark.1, "Quantick Q", "at {ppp}");
        assert_eq!(light, dark, "at {ppp}");
    }
}
