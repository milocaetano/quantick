//! The widget panes, docked as floating windows over the chart. Each pane is
//! one [`WIDGET_SURFACES`] line: its id, header title, the feed capability
//! it needs and its headless scene builder. The shared scene painter draws
//! every scene, the control plane opens, closes and reads them, and
//! `QUANTICK_WIDGETS=<id,...>` opens them for a capture. The "+" menu
//! adopts this list later.

use std::collections::BTreeMap;

use eframe::egui::{self, RichText};
use quantick_appearance::Token;
use quantick_control_handlers::widgets::{
    self as handlers, WidgetDeck, WidgetError, WidgetFeed, WidgetSpec,
};
use quantick_control_wire::widget::WidgetRead;
use quantick_engine::civil::TzOffset;

type ArrangementHost = quantick_workspace::arrangement::Arrangement<crate::shell::Tab>;
use crate::pane::PaneSide;
use quantick_stores::config::AppConfig;

#[rustfmt::skip]
pub(crate) const WIDGET_SURFACES: [WidgetSpec; 2] = [
    WidgetSpec { id: "depth", title: "DEPTH", gate: |caps| caps.book_capture, book: true, scene: handlers::depth_scene },
    WidgetSpec { id: "big_trades", title: "BIG TRADES", gate: |_| true, book: false, scene: handlers::big_trades_scene },
];

/// Whether a feed with `capabilities` serves the surface `id`.
pub(crate) fn serves(id: &str, capabilities: &quantick_stores::config::FeedCapabilities) -> bool {
    (WIDGET_SURFACES.iter()).any(|spec| spec.id == id && (spec.gate)(capabilities))
}

/// A pane body's size before its window first lays out, and its window's.
const BODY: (f32, f32) = (440.0, 320.0);
const GAP: f32 = 12.0;

/// The open panes and the body size each last painted at.
#[derive(Default)]
pub(crate) struct WidgetSurfaces {
    deck: WidgetDeck,
    sizes: BTreeMap<&'static str, (f32, f32)>,
    #[cfg(any(feature = "harness", test))]
    hooked: bool,
}

/// Lend `run` what the panes read from the active tab, and its market.
fn with_feed<R>(
    tabs: &mut ArrangementHost,
    (config, tz): (&AppConfig, TzOffset),
    run: impl FnOnce(WidgetFeed<'_>, String) -> R,
) -> R {
    let tab_id = tabs.active_id();
    let tab = tabs.runtime_mut(tabs.active_index());
    let capabilities = tab.capabilities(config);
    let market = format!(
        "{} · {}",
        tab.core.symbol,
        tab.core.feed_display_name(config)
    );
    let setup = config.widget_setup(&tab.core.feed_id, &tab.core.symbol);
    let pane = tab.pane_mut(PaneSide::Flow);
    let at_ms = pane
        .orderflow
        .as_ref()
        .and_then(|view| view.last_event_ms());
    let book = pane
        .orderflow
        .as_ref()
        .map(|view| quantick_control_handlers::orderflow::OrderflowEngine::book(&**view));
    run(
        WidgetFeed {
            tab_id,
            capabilities,
            ladder: book.and_then(|book| book.1).zip(at_ms),
            earlier: None,
            fallback_tick: book.map(|book| book.2).unwrap_or_default(),
            trades: pane.series.state.trades(),
            setup: &setup,
            tz,
            prints: None,
        },
        market,
    )
}

/// Draw every open pane in its own window, laid out for the size its body
/// had last frame; the panes whose close button was pressed.
pub(crate) fn draw(
    ctx: &egui::Context,
    surfaces: &mut WidgetSurfaces,
    tabs: &mut ArrangementHost,
    reads: (&AppConfig, TzOffset),
) -> Vec<&'static str> {
    #[cfg(any(feature = "harness", test))]
    surfaces.apply_hook();
    let (open, mut closed) = (surfaces.deck.open_ids(), Vec::new());
    if open.is_empty() {
        return closed;
    }
    // The header row on top of a `BODY` body, so a read before the first
    // paint lays out what the window then shows.
    let header =
        ctx.global_style().spacing.interact_size.y + ctx.global_style().spacing.item_spacing.y;
    let palette = crate::theme::get(ctx);
    let ink = |on: bool| {
        *palette.get(if on {
            Token::TextPrimary
        } else {
            Token::TextFaint
        })
    };
    with_feed(tabs, reads, |feed, market| {
        for id in open {
            let Ok(spec) = handlers::find(&WIDGET_SURFACES, id) else {
                continue;
            };
            let slot = WIDGET_SURFACES
                .iter()
                .position(|each| each.id == id)
                .unwrap_or(0);
            let corner = egui::pos2(
                GAP + (slot % 3) as f32 * (BODY.0 + GAP),
                90.0 + (slot / 3) as f32 * (BODY.1 + 4.0 * GAP),
            );
            let size = surfaces.sizes.get(id).copied().unwrap_or(BODY);
            let scene = surfaces.deck.scene(spec, &feed, size);
            let mut shown = true;
            egui::Window::new(spec.title)
                .id(window_id(id))
                .title_bar(false)
                .default_pos(corner)
                .default_size(egui::vec2(BODY.0, BODY.1 + header))
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(spec.title)
                                .monospace()
                                .strong()
                                .color(ink(true)),
                        );
                        ui.label(RichText::new(&market).small().color(ink(false)));
                        for (chip, on) in &scene.chips {
                            ui.label(RichText::new(chip).monospace().small().color(ink(*on)));
                        }
                        shown = !ui.small_button("×").clicked();
                    });
                    let (rect, _) =
                        ui.allocate_exact_size(ui.available_size(), egui::Sense::hover());
                    crate::scene_painter::paint(
                        &ui.painter_at(rect),
                        rect.min,
                        &scene.prims,
                        &palette,
                    );
                    surfaces.sizes.insert(id, (rect.width(), rect.height()));
                });
            if !shown {
                closed.push(id);
            }
        }
    });
    closed
}

fn window_id(id: &str) -> egui::Id {
    egui::Id::unique(("widget", id))
}

/// Whether `layer` is a widget's window.
pub(crate) fn is_window(layer: egui::Id) -> bool {
    WIDGET_SURFACES
        .iter()
        .any(|spec| window_id(spec.id) == layer)
}

impl WidgetSurfaces {
    /// One control call: open or close the pane `id` when `open` says so,
    /// then what it paints for the active tab of `tabs`; or why not.
    pub(crate) fn widget(
        &mut self,
        tabs: &mut ArrangementHost,
        reads: (&AppConfig, TzOffset),
        id: &str,
        open: Option<bool>,
    ) -> Result<WidgetRead, WidgetError> {
        let spec = handlers::find(&WIDGET_SURFACES, id)?;
        if let Some(open) = open {
            self.deck.set_open(spec.id, open);
        }
        let size = self.sizes.get(spec.id).copied().unwrap_or(BODY);
        with_feed(tabs, reads, |feed, market| {
            let state = handlers::state(spec, &self.deck, &feed.capabilities);
            Ok(handlers::read(
                state,
                market,
                self.deck.scene(spec, &feed, size),
            ))
        })
    }
}

#[cfg(any(feature = "harness", test))]
impl WidgetSurfaces {
    /// Open what `QUANTICK_WIDGETS` lists, once, on the first frame.
    fn apply_hook(&mut self) {
        if !std::mem::replace(&mut self.hooked, true) {
            let ids = quantick_feed::hooks::captured::var("QUANTICK_WIDGETS").unwrap_or_default();
            self.deck.open_listed(&WIDGET_SURFACES, &ids);
        }
    }
}

#[cfg(any(feature = "harness", test))]
quantick_feed::hooks::declare_hooks![
    /// `=<ids>`: opens these widget panes
    "QUANTICK_WIDGETS"
];
