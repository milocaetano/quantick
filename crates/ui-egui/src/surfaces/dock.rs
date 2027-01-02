//! The right dock: one tabbed panel for everything a trader keeps open while
//! trading.
//!
//! Tabs — Session, Trading, Trades (Indicators docks here when it lands) — replace
//! the stack of left `SidePanel`s: the chart pays the dock width once, not per
//! panel. The 36 px tab strip stays visible when the dock is collapsed; clicking
//! the active tab collapses, clicking any other switches. The L2 and Bubbles
//! settings live in the flow pane's own panel, [`crate::orderflow_panel`].

use super::{BorrowedSurfaceEnv, PaperPanelEffects, PaperPanelEnv, SurfaceResponse, ViewContext};
use crate::paper_trading::account_route;
use eframe::egui;
use egui_phosphor::regular as icons;
use quantick_engine::Side;
use quantick_paper::route::strip_hover;
pub use quantick_ui_model::dock::tab_icon;
use quantick_ui_model::dock::{Intent, Model};
use quantick_ui_model::{Slot, UpdateSession};
use quantick_workspace::dock::{DOCK_MAX_WIDTH, DOCK_MIN_WIDTH, DockTab};

use crate::paper_trading::TradingTabAction;
use crate::theme;
use crate::widgets::{IconButton, RAIL_ICON};

/// Width of the always-visible tab strip, in pixels.
pub const TAB_STRIP_WIDTH: f32 = 36.0;
/// Radius of the open-position badge on the Trading strip icon, in pixels.
const BADGE_RADIUS_PX: f32 = 3.5;

/// Behind the ticket's title while orders go to the simulator.
const SIMULATED_HELP: &str = "Simulated fills from the tape - no broker. A market order fills at \
     the next print; a limit at its own price when the tape trades at or through it; a stop at \
     the print that triggers it. Nothing here touches a real account. Money comes from the point \
     value you declared, else from instruments.toml.";

/// Draw the strip and, when a tab is open, its body panel.
fn draw(
    dock: &mut UpdateSession<'_, Model>,
    ui: &mut egui::Ui,
    env: &mut PaperPanelEnv<'_>,
) -> PaperPanelEffects {
    let ctx = &ui.ctx().clone();
    let palette = theme::get(ctx);
    let mut response = PaperPanelEffects::default();
    if !dock.state().visible() {
        return response;
    }

    let strip = egui::Id::unique((ctx.viewport_id(), "dock_strip"));
    let shown = egui::Panel::right(strip)
        .exact_size(TAB_STRIP_WIDTH)
        .resizable(false)
        .frame(crate::panel_chrome::line_inside(
            egui::Frame::NONE
                .fill(palette.chrome())
                .inner_margin(egui::Margin::symmetric(3, 8)),
            |m| m.left = -1,
        ))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            response.open_alerts = IconButton::new(icons::BELL, RAIL_ICON)
                .strong()
                .active(env.facts.alerts_open)
                .hover_text("Alerts")
                .show(ui)
                .clicked();
            let position = env.paper.position_summary();
            for tab in DockTab::ALL {
                if tab == DockTab::Plugins {
                    let open = dock.state().tab() == Some(tab);
                    let asked = env.facts.plugins;
                    let asked = asked.and_then(|p| super::plugin_panel::strip(ui, p, open));
                    asked.into_iter().for_each(|intent| dock.update(intent));
                    continue;
                }
                let button = IconButton::new(tab_icon(tab), RAIL_ICON)
                    .strong()
                    .active(dock.state().tab() == Some(tab))
                    .hover_text(&strip_hover(tab, position.as_ref()))
                    .show(ui);
                // An open position must be findable from the chrome even
                // with the tab closed: the badge wears the side's own
                // color (amber stays reserved for provenance).
                if tab == DockTab::Trading
                    && let Some(summary) = &position
                {
                    let prims = quantick_appearance::chrome_scene::dock_badge(
                        crate::scene_painter::boxed(button.rect),
                        BADGE_RADIUS_PX,
                        summary.side == Side::Buy,
                    );
                    crate::scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &prims, &palette);
                }
                if button.clicked() {
                    dock.update(Intent::Select(tab));
                }
            }
        });
    crate::dock::note_panel(ctx, strip, shown.response.rect);

    if let Some(tab) = dock.state().tab() {
        let mut open_ticket = false;
        let mut collapse = false;
        let mut toggled = None;
        let open = dock.state().ticket();
        let id = egui::Id::unique((ctx.viewport_id(), "dock_body", tab.index()));
        let panel = egui::Panel::right(id)
            .resizable(true)
            .default_size(dock.state().width(tab))
            .size_range(DOCK_MIN_WIDTH..=DOCK_MAX_WIDTH)
            .frame(crate::panel_chrome::line_inside(
                if plated(tab) {
                    crate::panel_chrome::ground(ctx)
                } else {
                    egui::Frame::NONE
                        .fill(palette.chrome())
                        .inner_margin(egui::Margin::symmetric(10, 8))
                },
                |m| m.left = -1,
            ))
            .show(ui, |ui| {
                let mut export = false;
                let route = env.facts.route.filter(|_| tab == DockTab::Trading);
                let named = env.facts.plugins.and_then(|p| p.title(tab));
                let simulated =
                    tab == DockTab::Trading && !env.paper.account().route_kind().is_broker();
                let help = simulated.then_some(SIMULATED_HELP);
                draw_tab_header(ui, (tab, route, named, help), &mut collapse, |ui| {
                    if tab == DockTab::Trades
                        && ui
                            .small_button(icons::DOWNLOAD_SIMPLE)
                            .on_hover_text("export these trades to a CSV file")
                            .clicked()
                    {
                        export = true;
                    }
                });
                if export {
                    env.paper.account_mut().start_export();
                }
                match tab {
                    DockTab::Session => draw_session_tab(ui, env, &mut response),
                    DockTab::Trading => {
                        // This body scrolls (audit paper m3): a stack of pending
                        // orders used to clip the session summary and the report
                        // button with no way to reach them.
                        let scrolled = egui::ScrollArea::vertical()
                            .auto_shrink([false, true])
                            .scroll_source(egui::scroll_area::ScrollSource::ALL)
                            .show(ui, |ui| {
                                if let Some(sheet) = env.facts.route {
                                    response.route = account_route::draw_route_block(ui, sheet);
                                }
                                env.paper.draw_trading_tab(ui, env.facts.kill, open)
                            });
                        match scrolled.inner {
                            Some(TradingTabAction::PickTradesDir) => {
                                response.pick_trades_dir = true;
                            }
                            Some(TradingTabAction::Route(press)) => response.route = Some(press),
                            Some(TradingTabAction::Section(section)) => toggled = Some(section),
                            None => {}
                        }
                    }
                    // The ledger manages its own scroll (a virtualised
                    // list with a pinned totals strip).
                    DockTab::Trades => {
                        let action =
                            (env.paper).draw_trades_tab(ui, env.timezone, env.facts.live_journals);
                        open_ticket = response.ledger(action);
                    }
                    // Picked on the strip this frame: the rail is read on the next.
                    DockTab::Strategies => match env.facts.strategies {
                        Some(rail) => rail.show(ui),
                        None => ui.ctx().request_repaint(),
                    },
                    DockTab::Plugins => (env.facts.plugins.iter())
                        .for_each(|shown| super::plugin_panel::show(ui, shown)),
                }
            });
        crate::dock::note_panel(ctx, id, panel.response.rect);
        dock.update(Intent::RememberWidth {
            tab,
            width: panel.response.rect.width(),
        });
        if let Some(section) = toggled {
            dock.update(Intent::ToggleTicket(section));
            ctx.request_repaint();
        }
        if collapse {
            dock.update(Intent::Collapse);
        }
        if open_ticket {
            dock.update(Intent::OpenTab(DockTab::Trading));
        }
    }
    response
}

/// The tabs that wear the settings panels' ground and title plate.
fn plated(tab: DockTab) -> bool {
    matches!(tab, DockTab::Trades | DockTab::Session)
}

/// Title row shared by every tab, with the collapse affordance and one
/// optional action slot left of it (the Trades tab's export lives there).
/// A [`plated`] tab writes it on the settings panels' title plate.
fn draw_tab_header(
    ui: &mut egui::Ui,
    (tab, route, plugin, help): (
        DockTab,
        Option<&quantick_paper::route::Sheet>,
        Option<&str>,
        Option<&str>,
    ),
    collapse: &mut bool,
    actions: impl FnOnce(&mut egui::Ui),
) {
    let palette = theme::get(ui.ctx());
    let row = |ui: &mut egui::Ui| {
        let ink = (ui.visuals().override_text_color).unwrap_or(palette.text_primary());
        let title = plugin.unwrap_or_else(|| quantick_paper::route::dock_title(tab, route));
        let ink = route.map_or(ink, |sheet| account_route::tone_color(sheet.tone, ink));
        let words = egui::RichText::new(title).color(ink);
        let words = if tab == DockTab::Trading {
            crate::paper_trading::bold(ui, words)
        } else {
            words.strong()
        };
        let title = ui.label(words);
        if let Some(help) = help {
            title.on_hover_text(help);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            // `×` is Latin-1, so it renders in egui's default proportional
            // font without borrowing an icon that means "delete".
            if ui
                .small_button("×")
                .on_hover_text("collapse the dock to its tab strip")
                .clicked()
            {
                *collapse = true;
            }
            actions(ui);
        });
    };
    if plated(tab) {
        crate::panel_chrome::title_plate(ui, |ui| ui.horizontal(row));
    } else {
        ui.horizontal(row);
        // The ticket's first card is its own divider.
        if tab != DockTab::Trading {
            ui.separator();
        }
    }
}

/// The recording that plays, and under it the replay page.
fn draw_session_tab(
    ui: &mut egui::Ui,
    env: &mut PaperPanelEnv<'_>,
    response: &mut PaperPanelEffects,
) {
    if let Some(link) = env.replay {
        let palette = theme::get(ui.ctx());
        ui.label(
            egui::RichText::new(link.label())
                .color(palette.amber())
                .strong(),
        );
        ui.small(format!("file: {}", link.session.path.display()));
        ui.small(format!("side source: {}", link.side_source()));
        ui.add_space(6.0);
        if ui
            .button("Close replay")
            .on_hover_text("go back to the live feed")
            .clicked()
        {
            response.close_replay = true;
        }
        ui.separator();
    }
    if let Some(page) = env.facts.replay_page.as_mut() {
        page(ui);
    }
}

#[derive(Default)]
pub(crate) struct View;
impl super::View<Model> for View {
    fn paint_borrowed(
        &mut self,
        session: &mut UpdateSession<'_, Model>,
        target: &mut ViewContext<'_>,
        slot: Slot,
        env: Option<&mut BorrowedSurfaceEnv<'_>>,
    ) -> SurfaceResponse {
        let Some(BorrowedSurfaceEnv::Paper(env)) = env else {
            return SurfaceResponse::default();
        };
        if slot == Slot::FrameTailPaperPanels {
            env.paper.draw_report_window(target.context(), env.timezone);
            return SurfaceResponse::default();
        }
        if slot != Slot::LateEdgePanels {
            return SurfaceResponse::default();
        }
        let Some(ui) = target.ui.as_deref_mut() else {
            return SurfaceResponse::default();
        };
        let paper = draw(session, ui, env);
        paper_effects(paper)
    }
}
pub(crate) fn effects((): ()) -> SurfaceResponse {
    SurfaceResponse::default()
}
/// The paper pass's asks, as the typed effect the paper host executes.
pub(crate) fn paper_effects(paper: PaperPanelEffects) -> SurfaceResponse {
    SurfaceResponse::effect_if(
        paper != PaperPanelEffects::default(),
        super::HostEffect::PaperPanel(paper),
    )
}

#[cfg(test)]
#[path = "dock/tests.rs"]
pub(super) mod tests;

pub(crate) type DockSurface = super::Adapter<Model, View>;

/// The dock's late pass with an environment that borrows another surface,
/// which the registry's own pass cannot lend.
pub(crate) fn draw_dock(
    dock: &mut DockSurface,
    target: &mut ViewContext<'_>,
    env: &mut BorrowedSurfaceEnv<'_>,
) -> SurfaceResponse {
    let mut response = SurfaceResponse::default();
    let returned = dock.with_updates(
        |effect| response.merge(effect),
        |view, session| {
            let slot = Slot::LateEdgePanels;
            super::View::paint_borrowed(view, session, target, slot, Some(env))
        },
    );
    response.merge(returned);
    response
}
