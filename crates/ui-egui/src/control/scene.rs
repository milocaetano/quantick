//! The window's side of the semantic scene: what it painted, lent as plain rows.
//!
//! Every decision — the walk order, the ceiling, the reason codes, the labels
//! no surface paints — is `quantick_control_handlers::scene`'s. This adapter
//! reads the tabs, panes and chrome the frame already keeps, turns each
//! `egui::Rect` into a [`ScreenRect`], and resolves the words that come from
//! the UI model, so the scene and the screen cannot disagree.

use crate::scene_painter::EguiRect;
use crate::toolrail::ToolRailExt as _;
pub(crate) use quantick_control_handlers::wire::scene::*;

use crate::app::{ChromePort, TabsPort};
use eframe::egui;
use quantick_chart_interaction::pane::PaneSide;
use quantick_chart_interaction::tool_rail::RailControl;
use quantick_control_handlers::scene::{
    DockLend, DrawnRow, FeedDrawn, FeedLend, HeaderRow, PaneRow, QuickRangeRow, SceneLens,
    SceneSource, ScreenRect, StripRow, TitleBar,
};
use quantick_control_handlers::wire::settings_sections::SettingsSection;
use quantick_control_handlers::workspace_book::cell_menu::CellRow;

use super::types::visible_panes;

/// What is on screen, as the scope publishes it.
pub(crate) fn scene_snapshot<P: TabsPort + ChromePort + ?Sized>(app: &P) -> SceneSnapshot {
    quantick_control_handlers::scene::scene_snapshot(&Painted(app))
}

impl<P: TabsPort + ChromePort + ?Sized> SceneLens<P> for super::registry::Lens {
    fn scene(host: &P) -> SceneSnapshot {
        scene_snapshot(host)
    }
}

/// The window's ports, read as the scene walk asks.
struct Painted<'a, P: ?Sized>(&'a P);

impl<P: TabsPort + ?Sized> Painted<'_, P> {
    fn active(&self) -> &crate::shell::Tab {
        let tabs = self.0.tab_reads().tabs();
        &tabs[tabs.active_index()]
    }
}

fn screen(rect: egui::Rect) -> ScreenRect {
    ScreenRect {
        min_x: rect.min.x,
        min_y: rect.min.y,
        width: rect.width(),
        height: rect.height(),
    }
}

fn drawn_row(control: &crate::toolbar::DrawnControl) -> DrawnRow<'_> {
    DrawnRow {
        id: &control.id,
        label: &control.label,
        description: control.description.as_deref(),
        selected: control.selected,
        capability: control.capability,
        rect: screen(control.rect),
    }
}

impl<P: TabsPort + ChromePort + ?Sized> SceneSource for Painted<'_, P> {
    fn captured(&self) -> Option<&SceneSnapshot> {
        self.0.capture_scene()
    }

    fn window_id(&self) -> u64 {
        self.0.tab_reads().tabs().windows().presented().0
    }

    fn active_tab_id(&self) -> u64 {
        self.0.tab_reads().tabs().active_id()
    }

    fn focused_side(&self) -> PaneSide {
        self.active().focused_side()
    }

    fn title_bar(&self) -> Option<TitleBar> {
        let title = self.0.chrome_reads().title_bar()?;
        Some(TitleBar {
            home_shown: title.surface.is_home(),
            maximized: title.maximized,
            minimized: title.minimized,
            kebab_pressed: title.kebab_pressed,
            home: title.strip.home.map(screen),
            add: title.strip.add.map(screen),
            overflow: title.strip.overflow.map(screen),
        })
    }

    fn visit_title_controls(&self, visit: &mut dyn FnMut(&'static str, ScreenRect)) {
        for (id, rect) in self
            .0
            .chrome_reads()
            .title_bar()
            .into_iter()
            .flat_map(|t| &t.controls)
        {
            visit(id, screen(*rect));
        }
    }

    fn visit_panes(&self, visit: &mut dyn FnMut(PaneRow)) {
        for (pane, side) in visible_panes(self.active()) {
            visit(PaneRow {
                pane_id: pane.id,
                side,
                shown: pane.flow_header_state().map(|state| state.shown_view),
                rect: pane.frame.chart_area.map(|chart| screen(chart.egui())),
            });
        }
    }

    fn visit_dividers(&self, visit: &mut dyn FnMut(u64, u64, ScreenRect)) {
        let tab = self.active();
        let Some((_, bands)) =
            crate::shell::canvas::context_stack_geometry(&tab.canvas, &tab.time_panes)
        else {
            return;
        };
        for (index, divider) in bands.dividers.iter().enumerate() {
            // A divider sits between two drawn context panes; one that lost
            // a neighbour is not reported.
            let (Some(upper), Some(lower)) = (tab.pane_at(index + 1), tab.pane_at(index + 2))
            else {
                continue;
            };
            visit(upper.id, lower.id, screen(*divider));
        }
    }

    fn visit_quick_range(&self, visit: &mut dyn FnMut(QuickRangeRow)) {
        use crate::surfaces::drawing_chrome::QuickRangeActionUi as _;
        for control in self
            .0
            .chrome_reads()
            .quick_range_actions()
            .into_iter()
            .flatten()
        {
            visit(QuickRangeRow {
                action: control.action,
                capability_id: control.action.capability_id(),
                unavailable_reason: control.unavailable_reason,
                rect: screen(control.rect),
            });
        }
    }

    fn visit_pane_headers(&self, visit: &mut dyn FnMut(HeaderRow<'_>)) {
        use quantick_control_handlers::orderflow_settings as settings;
        let tab = self.active();
        let capabilities = tab.capabilities(self.0.tab_reads().config());
        let style = self.0.chrome_reads().style();
        let folds = self.0.tab_reads().tabs().panel_folds();
        for control in &tab.ui.menus.drawn {
            visit(HeaderRow::Menu(drawn_row(control)));
        }
        for (pane, _) in tab.panes() {
            let flow = pane.flow_header_state();
            for &(control, rect) in &pane.frame.header_controls {
                let glyph = |toggle| pane.header_glyph(toggle, style, capabilities);
                let panel = |control| {
                    settings::scene_row(
                        control,
                        &tab.tape().settings_panel,
                        folds,
                        &tab.core.symbol,
                    )
                };
                visit(HeaderRow::Control {
                    pane_id: pane.id,
                    control,
                    row: quantick_ui_model::pane_header::scene_row(
                        control,
                        flow.as_ref(),
                        glyph,
                        panel,
                    ),
                    rect: screen(rect),
                });
            }
            if let Some((closed, rect)) = crate::pane::lane_rail::painted_rail(pane) {
                visit(HeaderRow::LaneRail {
                    pane_id: pane.id,
                    closed,
                    rect: screen(rect),
                });
            }
        }
    }

    fn visit_toolbar(&self, visit: &mut dyn FnMut(DrawnRow<'_>)) {
        for control in self.0.chrome_reads().toolbar {
            visit(drawn_row(control));
        }
    }

    fn visit_cell_menu(&self, visit: &mut dyn FnMut(&CellRow, ScreenRect)) {
        for (row, rect) in self.0.chrome_reads().cell_menu() {
            visit(row, screen(*rect));
        }
    }

    fn visit_rail(&self, visit: &mut dyn FnMut(&RailControl)) {
        for control in self.0.chrome_reads().tool_rail().painted_controls() {
            visit(&control);
        }
    }

    fn magnet(&self) -> Option<bool> {
        let rail = self.0.chrome_reads().tool_rail();
        rail.magnet_painted().then(|| rail.magnet())
    }

    fn dock(&self) -> Option<DockLend<'_>> {
        let chrome = self.0.chrome_reads();
        let dock = chrome.dock();
        dock.visible().then(|| DockLend {
            open: dock.tab(),
            alerts_open: chrome.alerts_open,
            route: chrome.route,
        })
    }

    fn settings_section(&self) -> Option<SettingsSection> {
        self.0.chrome_reads().settings_section()
    }

    fn feed_drawn(&self) -> FeedDrawn {
        let drawn = self.0.chrome_reads().feed_drawn();
        FeedDrawn {
            chip: drawn.chip.map(screen),
            reconnect: drawn.reconnect.map(screen),
        }
    }

    fn feed_status(&self) -> FeedLend<'_> {
        let (reads, chrome, tab) = (self.0.tab_reads(), self.0.chrome_reads(), self.active());
        // The wall clock is the window's to read; the stall it dates is lent.
        let stall = tab.stall_at(
            reads.config(),
            quantick_shell_runtime::metrics::wall_clock_ms(),
        );
        FeedLend {
            word: chrome
                .feed_word()
                .unwrap_or(crate::feed_notice::OFFLINE_LABEL),
            roll: tab.link.roll_offer(),
            primary: quantick_sources::notice_report::popup_primary(
                &tab.link.notice,
                stall.as_ref(),
            ),
            popup_open: chrome.feed_popup_open(),
            offered: chrome.feed_reconnect_offered(),
        }
    }

    fn visit_strip(&self, visit: &mut dyn FnMut(StripRow<'_>) -> bool) {
        let (tabs, config) = (self.0.tab_reads().tabs(), self.0.tab_reads().config());
        let title = self.0.chrome_reads().title_bar();
        for index in tabs.window_indices(tabs.windows().presented()) {
            let (tab_id, tab) = (tabs.id_at(index), &tabs[index]);
            let drawn = title.and_then(|t| t.strip.tab_ids.iter().find(|d| d.0 == tab_id));
            let row = StripRow {
                tab_id,
                label: tab.core.chip_label(),
                rect: drawn.map(|&(_, rect, ..)| screen(rect)),
                description: drawn.map(|&(.., stage, corner)| {
                    let (_, quote) = crate::app::title_bar::tab_face(tab, config);
                    quantick_ui_model::chrome_tab_strip::tab_words(corner, quote.scene_words(stage))
                }),
            };
            if !visit(row) {
                return;
            }
        }
    }
}
