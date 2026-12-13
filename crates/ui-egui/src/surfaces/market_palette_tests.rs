use crate::panel_test_support::TestPass as _;
use crate::panel_test_support::ShowInRoot as _;
use super::*;
use quantick_workspace::market_list::{
    CatalogMarket, MarketSnapshot, PaletteIntent, Venue, VenueKind,
};
use std::time::Instant;

const SCREEN: egui::Vec2 = egui::vec2(1000.0, 700.0);
/// Off the palette, on the scrim.
const OUTSIDE: egui::Pos2 = egui::pos2(20.0, 650.0);

/// Binance with BTCUSDT and ETHUSDT from the config and PEPEUSDT added by
/// the trader; no tab shows any of them.
fn snapshot() -> MarketSnapshot {
    let market = |symbol: &str| CatalogMarket {
        feed_id: "binance".to_owned(),
        symbol: symbol.to_owned(),
        asset: symbol.to_owned(),
        aliases: Vec::new(),
        user_added: symbol == "PEPEUSDT",
    };
    MarketSnapshot {
        venues: vec![Venue {
            feed_id: "binance".to_owned(),
            name: "Binance".to_owned(),
            chip: 'B',
            kind: VenueKind::Live,
            bar: Some("tick:50".to_owned()),
            bridged: false,
        }],
        markets: ["BTCUSDT", "ETHUSDT", "PEPEUSDT"].map(market).to_vec(),
        starter_feed: "binance".to_owned(),
        workspaces: vec!["Default".to_owned(), "Scalp".to_owned()],
        ..MarketSnapshot::default()
    }
}

struct Frame {
    output: egui::FullOutput,
    response: SurfaceResponse,
    /// A press reached the chart drawn under the palette.
    chart_pressed: bool,
    /// A press reached the tab strip above the chart, as the window's
    /// chrome draws it before the surfaces.
    strip_pressed: bool,
}

/// One frame: a tab strip panel and a chart-sized button under
/// everything, as the window draws them, then the palette.
fn frame(
    surface: &mut MarketPaletteSurface,
    ctx: &egui::Context,
    events: Vec<egui::Event>,
) -> Frame {
    let markets = Arc::new(snapshot());
    let (mut response, mut chart_pressed) = (SurfaceResponse::default(), false);
    let mut strip_pressed = false;
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
        events,
        ..Default::default()
    };
    let output = ctx.test_pass(input, |ctx| {
        egui::Panel::top("strip").show_in_root(ctx, |ui| {
            let tab = ui.button("BTCUSDT tab");
            strip_pressed = tab.clicked() || tab.is_pointer_button_down_on();
        });
        egui::CentralPanel::default().show_in_root(ctx, |ui| {
            let chart = ui.add_sized(ui.available_size(), egui::Button::new("chart"));
            chart_pressed = chart.clicked() || chart.is_pointer_button_down_on();
        });
        let mut env = SurfaceEnv::quiet(Instant::now());
        env.markets = Some(&markets);
        response = surface.draw(ctx, &env);
    });
    Frame {
        output,
        response,
        chart_pressed,
        strip_pressed,
    }
}

fn painted(output: &egui::FullOutput, needle: &str) -> bool {
    (output.shapes.iter()).any(|shape| {
        matches!(&shape.shape, egui::epaint::Shape::Text(text) if text.galley.text() == needle)
    })
}

fn settle(surface: &mut MarketPaletteSurface, ctx: &egui::Context) -> Frame {
    (0..3)
        .map(|_| frame(surface, ctx, Vec::new()))
        .last()
        .expect("three frames")
}

fn text_rect(output: &egui::FullOutput, needle: &str) -> egui::Rect {
    (output.shapes.iter())
        .find_map(|shape| match &shape.shape {
            egui::epaint::Shape::Text(text) if text.galley.text() == needle => {
                Some(text.visual_bounding_rect())
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("{needle} is painted"))
}

fn press(at: egui::Pos2, pressed: bool) -> Vec<egui::Event> {
    vec![
        egui::Event::PointerMoved(at),
        egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        },
    ]
}

fn click(surface: &mut MarketPaletteSurface, ctx: &egui::Context, at: egui::Pos2) -> [Frame; 2] {
    [true, false].map(|pressed| frame(surface, ctx, press(at, pressed)))
}

fn key(key: Key) -> Vec<egui::Event> {
    vec![egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }]
}

fn selected(surface: &mut MarketPaletteSurface) -> String {
    let markets = snapshot();
    let palette = surface.model_state.open.as_mut().expect("open");
    let listing = list::list_markets(&markets.world(), palette.query());
    palette
        .selected_row(&listing)
        .expect("a row")
        .symbol
        .clone()
}

fn focused(ctx: &egui::Context) -> Option<egui::Id> {
    ctx.memory(|memory| memory.focused())
}

fn query_id() -> egui::Id {
    egui::Id::unique("market_palette").with("query")
}

#[test]
fn market_footer_fits_long_queries() {
    for width in [460.0, 640.0] {
        for query in [
            "",
            "no-market-match",
            "very-long-market-symbol-that-is-not-configured",
            ">",
        ] {
            let ctx = egui::Context::default();
            let mut adapter = MarketPaletteSurface::new(View, effects);
            adapter.update(Intent::Open {
                query: query.into(),
                switching: None,
            });
            let mut data = snapshot();
            let workspace = "A long workspace name with several words";
            data.workspaces = vec![workspace.into()];
            adapter.update(Intent::Workspace(workspace.into()));
            adapter.update(Intent::Refresh(Arc::new(data)));
            let output = ctx.test_pass(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width + 16.0, 300.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show_in_root(ctx, |ui| {
                        ui.set_width(width);
                        adapter.with_updates(
                            |_| {},
                            |_, session| draw_footer(ui, session, &[workspace]),
                        );
                    });
                },
            );
            for shape in &output.shapes {
                if let egui::Shape::Rect(rect) = &shape.shape {
                    assert!(
                        shape.clip_rect.expand(1.0).contains_rect(rect.rect),
                        "footer control stays reachable inside its effective clip"
                    );
                }
            }
            let texts: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|shape| {
                    if let egui::Shape::Text(t) = &shape.shape {
                        let rect = t.visual_bounding_rect();
                        assert!(
                            shape.clip_rect.expand(1.0).contains_rect(rect),
                            "footer text is inside the effective clip: {}",
                            t.galley.text()
                        );
                        Some((t.galley.text(), rect))
                    } else {
                        None
                    }
                })
                .collect();
            for (i, (name, rect)) in texts.iter().enumerate() {
                assert!(
                    rect.right() <= width + 9.0,
                    "{query}: {name} exceeds footer {rect:?}"
                );
                for (other, bounds) in &texts[i + 1..] {
                    assert!(
                        !rect.shrink(1.0).intersects(*bounds),
                        "{query}: {name} overlaps {other}"
                    );
                }
            }
        }
    }
}

/// Hovering selects a row only while the pointer moves; a pointer resting
/// on a row leaves Up and Down in charge.
#[test]
fn a_resting_pointer_leaves_the_keyboard_selection_alone() {
    let ctx = egui::Context::default();
    let mut surface = MarketPaletteSurface::new(View, effects);
    surface.update(Intent::Open {
        query: "".into(),
        switching: None,
    });
    let shown = settle(&mut surface, &ctx);
    let eth = text_rect(&shown.output, "ETHUSDT").center();
    frame(
        &mut surface,
        &ctx,
        vec![egui::Event::PointerMoved(eth - egui::vec2(0.0, 4.0))],
    );
    frame(&mut surface, &ctx, vec![egui::Event::PointerMoved(eth)]);
    assert_eq!(
        selected(&mut surface),
        "ETHUSDT",
        "a moving pointer selects"
    );
    frame(&mut surface, &ctx, key(Key::ArrowDown));
    settle(&mut surface, &ctx);
    assert_eq!(
        selected(&mut surface),
        "PEPEUSDT",
        "the resting pointer does not take it back"
    );
}

/// The field has the keyboard when the palette opens; a click on the size
/// field keeps it there and moves the stop, and Tab moves both together.
#[test]
fn the_keyboard_and_the_focused_stop_move_together() {
    let ctx = egui::Context::default();
    let mut surface = MarketPaletteSurface::new(View, effects);
    surface.update(Intent::Open {
        query: "".into(),
        switching: None,
    });
    let shown = settle(&mut surface, &ctx);
    assert_eq!(focused(&ctx), Some(query_id()));
    click(&mut surface, &ctx, text_rect(&shown.output, "50").center());
    settle(&mut surface, &ctx);
    let size = focused(&ctx);
    assert_eq!(surface_focus(&mut surface), PaletteFocus::Bars);
    assert!(
        size.is_some() && size != Some(query_id()),
        "the size field kept it: {size:?}"
    );
    frame(&mut surface, &ctx, key(Key::Tab));
    settle(&mut surface, &ctx);
    assert_eq!(surface_focus(&mut surface), PaletteFocus::Workspace);
    let workspace = focused(&ctx);
    assert!(workspace.is_some() && workspace != size && workspace != Some(query_id()));
    frame(&mut surface, &ctx, key(Key::Tab));
    settle(&mut surface, &ctx);
    assert_eq!(surface_focus(&mut surface), PaletteFocus::Field);
    assert_eq!(focused(&ctx), Some(query_id()));
}

fn surface_focus(surface: &mut MarketPaletteSurface) -> PaletteFocus {
    surface.model_state.open.as_mut().expect("open").focus()
}

/// Delete edits the query while there is text after the cursor; at the
/// end it takes out the selected market the trader added.
#[test]
fn delete_edits_the_query_until_the_cursor_is_at_its_end() {
    let ctx = egui::Context::default();
    let mut surface = MarketPaletteSurface::new(View, effects);
    surface.update(Intent::Open {
        query: "pepe".into(),
        switching: None,
    });
    settle(&mut surface, &ctx);
    frame(&mut surface, &ctx, key(Key::ArrowLeft));
    let edited = frame(&mut surface, &ctx, key(Key::Delete));
    assert_eq!(edited.response.market(), None);
    assert_eq!(
        surface.model_state.open.as_mut().expect("open").query(),
        "pep"
    );
    frame(&mut surface, &ctx, key(Key::End));
    let removed = frame(&mut surface, &ctx, key(Key::Delete));
    assert_eq!(
        removed.response.market(),
        Some(PaletteIntent::Remove {
            feed_id: "binance".to_owned(),
            symbol: "PEPEUSDT".to_owned(),
        })
    );
}

/// The scrim is modal over the whole window: a click on it never reaches
/// the chart or the tab strip under it, and closes the palette as Escape
/// does, asking for nothing.
#[test]
fn a_click_on_the_scrim_closes_the_palette_and_never_reaches_the_window() {
    for target in ["chart", "strip"] {
        let ctx = egui::Context::default();
        let mut surface = MarketPaletteSurface::new(View, effects);
        surface.update(Intent::Open {
            query: "".into(),
            switching: None,
        });
        let shown = settle(&mut surface, &ctx);
        let at = match target {
            "chart" => OUTSIDE,
            _ => text_rect(&shown.output, "BTCUSDT tab").center(),
        };
        let reached = |frame: &Frame| frame.chart_pressed || frame.strip_pressed;
        let [down, up] = click(&mut surface, &ctx, at);
        assert!(
            !reached(&down) && !reached(&up),
            "the {target} saw the click"
        );
        assert_eq!(up.response.market(), None);
        assert!(
            !surface.model_state.is_open(),
            "a click on the {target}'s scrim closes"
        );
        settle(&mut surface, &ctx);
        let after = click(&mut surface, &ctx, at);
        assert!(
            after.iter().any(reached),
            "closed, the {target} is reachable"
        );
    }
}

/// A click that dismisses an open footer dropdown closes only the
/// dropdown; the next one on the scrim closes the palette.
#[test]
fn a_click_off_an_open_dropdown_closes_only_the_dropdown() {
    let ctx = egui::Context::default();
    let mut surface = MarketPaletteSurface::new(View, effects);
    surface.update(Intent::Open {
        query: "".into(),
        switching: None,
    });
    let shown = settle(&mut surface, &ctx);
    click(
        &mut surface,
        &ctx,
        text_rect(&shown.output, "Default").center(),
    );
    let listed = settle(&mut surface, &ctx);
    assert!(painted(&listed.output, "Scalp"), "the dropdown is open");
    click(&mut surface, &ctx, OUTSIDE);
    let after = settle(&mut surface, &ctx);
    assert!(surface.model_state.is_open(), "only the dropdown closed");
    assert!(!painted(&after.output, "Scalp"));
    click(&mut surface, &ctx, OUTSIDE);
    assert!(!surface.model_state.is_open());
}

/// The key hints are drawn in glyphs the window's fonts carry (egui's
/// own plus the bundled Phosphor font, as boot installs them); the
/// return arrow U+21B5 was not one of them and painted as a box.
#[test]
fn the_key_hints_use_glyphs_the_window_fonts_have() {
    let ctx = egui::Context::default();
    let mut fonts = egui::FontDefinitions::default();
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    ctx.set_fonts(fonts);
    let mut surface = MarketPaletteSurface::new(View, effects);
    surface.update(Intent::Open {
        query: "".into(),
        switching: None,
    });
    let shown = settle(&mut surface, &ctx);
    let font = FontId::proportional(12.0);
    let has = |text: &str| ctx.fonts_mut(|fonts| fonts.has_glyphs(&font, text));
    assert!(!has("\u{21b5}"), "the control: that glyph is missing");
    for hint in [
        format!("Ctrl {RETURN} background"),
        format!("Open  {RETURN}"),
    ] {
        assert!(painted(&shown.output, &hint), "{hint} is painted");
        assert!(has(&hint), "{hint} has every glyph");
    }
}

/// The frame Enter asks for something still paints the list under it.
#[test]
fn the_list_is_drawn_on_the_frame_a_key_asks_for_something() {
    let ctx = egui::Context::default();
    let mut surface = MarketPaletteSurface::new(View, effects);
    surface.update(Intent::Open {
        query: "".into(),
        switching: None,
    });
    settle(&mut surface, &ctx);
    let entered = frame(&mut surface, &ctx, key(Key::Enter));
    assert!(matches!(
        entered.response.market(),
        Some(PaletteIntent::Open(_))
    ));
    assert!(painted(&entered.output, "BTCUSDT"), "the rows are painted");
}
