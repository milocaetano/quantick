//! The canvas stage's overlays and what the canvas answers the frame tail.
//!
//! The chart itself is drawn by the active tab through its own
//! [`CanvasChrome`](crate::shell::canvas::CanvasChrome) borrow; what lives here reads
//! that tab after it drew: the one overlay over the panes with no bars, and the
//! recovery popup the status word opens.

use eframe::egui;
use quantick_sources::recovery::Stall;

use crate::feed_notice;
use crate::floating_panes::screen_rect;
use crate::loading;
use crate::shell::Tab;
use crate::surfaces::drawing_chrome::DrawingChromeExt as _;

/// Synchronize the existing canvas owners before painting or accepting input.
pub(super) fn prepare(
    tabs: &mut crate::app::ArrangementHost,
    surfaces: &mut crate::surfaces::Surfaces,
    config: &quantick_stores::config::AppConfig,
    style: &crate::style::ChartStyle,
    background: Option<egui::Color32>,
) -> (
    egui::Color32,
    quantick_stores::config::FeedCapabilities,
    bool,
) {
    surfaces.drawing_chrome.edit().sync_content_editing(tabs);
    surfaces.retain_slot_scopes(quantick_ui_model::Slot::PaneHeader, |scope| {
        tabs.iter()
            .any(|tab| tab.panes().any(|(pane, _)| pane.id == scope))
    });
    let tab = &tabs[tabs.active_index()];
    (
        background.unwrap_or_else(|| crate::pane::background_color(style)),
        tab.capabilities(config),
        tab.side_note(config).is_some(),
    )
}

/// What the canvas answers for the stages after it: the feed chip and popup
/// the tail publishes, and whether a placement asked for its note typed.
#[derive(Debug, Default)]
pub(in crate::app) struct CanvasAnswers {
    /// The tab the popup speaks for, read before the canvas borrows the tabs.
    pub popup_tab: u64,
    pub popup_open: bool,
    pub notice_action: feed_notice::NoticeAction,
    pub chip_clicked: bool,
    pub dismissed: bool,
    /// Where the status word, the popup's door, and the tape cell's Reconnect
    /// landed. A feed that recovered while the popup was open closes it, rather
    /// than leaving a stale explanation over a chart that is fine again.
    pub drawn: quantick_ui_model::feed_notice::Drawn<egui::Rect>,
    /// Raised by a placement that wants its note typed, and handed to the
    /// drawing chrome: the flag belongs to the editor that owns the caret,
    /// not to the canvas that asks for it.
    pub begin_text_edit: bool,
}

impl CanvasAnswers {
    /// What the frame already knows before the canvas draws: which tab's popup
    /// this is, and what the status bar was just asked.
    pub(in crate::app) fn seeded(
        app: &crate::app::QuantickApp,
        popup_tab: u64,
        status: &crate::statusbar::StatusResponse,
    ) -> Self {
        Self {
            popup_tab,
            popup_open: app.surfaces.feed_notice.model_state.open() == Some(popup_tab),
            chip_clicked: status.word_clicked,
            drawn: status.drawn,
            notice_action: match (status.reconnect, status.gate_reconnect) {
                (true, _) => app.active_tab().link.quick_action(),
                (false, true) => feed_notice::NoticeAction::Reconnect,
                (false, false) => feed_notice::NoticeAction::None,
            },
            ..Self::default()
        }
    }
}

/// What the overlay calls the source: one with no transport is not the feed the
/// tab was opened on.
fn source_name<'a>(tab: &'a Tab, config: &'a quantick_stores::config::AppConfig) -> &'a str {
    if tab.capabilities(config).transport {
        tab.core.feed_display_name(config)
    } else {
        "recording"
    }
}

/// Measure whether the overlay's control fits before the status bar draws, so
/// exactly one of them offers it — Reconnect, or the popup's roll. On last
/// frame's rects: a resize can leave neither for its one frame, never both,
/// since the overlay checks again.
pub(super) fn settle_overlay_control(
    ctx: &egui::Context,
    tab: &mut Tab,
    config: &quantick_stores::config::AppConfig,
    now: i64,
) {
    let fits = tab
        .core
        .connection
        .overlay(source_name(tab, config), now)
        .zip(tab.empty_panes_rect().map(screen_rect))
        .is_some_and(|(words, rect)| {
            let label = tab.link.quick_action().label();
            loading::reconnect_fits(ctx, rect, &tab.core.symbol, &words, &label)
        });
    tab.core.connection.set_overlay_control_fits(fits);
}

/// The overlay over whatever panes have no bars, then the popup if it is open,
/// which speaks in the overlay's place so no headline appears twice. The panes
/// published their rects on the draw just before this, so these are this frame's
/// geometry rather than the previous one's.
pub(super) fn overlays(
    surface: &mut crate::surfaces::feed_notice::FeedNoticeSurface,
    ui: &mut egui::Ui,
    area: egui::Rect,
    tab: &Tab,
    config: &quantick_stores::config::AppConfig,
    (stall, now): (Option<&Stall>, i64),
    answers: &mut CanvasAnswers,
) {
    let feed_name = source_name(tab, config);
    if !answers.popup_open
        && let Some(words) = tab.core.connection.overlay(feed_name, now)
        && let Some(rect) = tab.empty_panes_rect().map(screen_rect)
    {
        let clock = (now, answers.popup_tab);
        let owns = tab.core.connection.overlay_owns_canvas();
        let palette = owns.then(|| tab.lead_pane().palette(ui.ctx()));
        let _palette = palette.map(|palette| crate::theme::scope(ui.ctx(), palette));
        let action = tab.link.quick_action();
        let label = action.label();
        let (_, pressed) = loading::draw_overlay(ui, rect, &tab.core.symbol, &words, &label, clock);
        if pressed {
            answers.notice_action = action;
        }
    }
    if let Some(chip) = answers.drawn.chip
        && answers.popup_open
    {
        surface.with_pass(
            quantick_ui_model::Slot::Overlay,
            |_| {},
            |view, _| {
                draw_recovery_popup(view, ui, (area, chip), tab, feed_name, stall, answers);
            },
        );
    }
}

fn draw_recovery_popup(
    view: &mut crate::surfaces::feed_notice::View,
    ui: &mut egui::Ui,
    (area, chip): (egui::Rect, egui::Rect),
    tab: &Tab,
    feed_name: &str,
    stall: Option<&Stall>,
    answers: &mut CanvasAnswers,
) {
    let held;
    let report = match feed_notice::report(&tab.link.notice, stall)
        .filter(feed_notice::Report::is_offline)
    {
        Some(report) => report,
        // Latched offline while the feed's own loop has gone back to "working":
        // the reason it gave is gone, the door still opens.
        None => {
            held = format!("{feed_name} has not come back");
            feed_notice::Report {
                headline: &held,
                next_step: Some(feed_notice::HELD_NEXT_STEP),
                needs_user: true,
                severity: feed_notice::Severity::Offline,
                primary: quantick_sources::recovery::Recovery::Reconnect,
                roll: None,
            }
        }
    };
    let report = report.with_roll(tab.link.roll_note());
    let (action, dismissed) = view.draw(ui, area, chip, &report);
    if action != feed_notice::NoticeAction::None {
        answers.notice_action = action;
    }
    answers.dismissed = dismissed;
}
