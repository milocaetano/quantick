//! What the interface says about the feed, and where it says it
//! (provenance, told at the size the news deserves).
//!
//! An empty chart is ambiguous. It looks the same whether the market is quiet,
//! MetaTrader is closed, the Python package was never installed, or the
//! contract does not exist for this account. So there has to be somewhere the
//! reason is written down, and something the trader can press once they have
//! read it.
//!
//! The chart a trader opens before the open has nothing wrong with it, so no
//! panel greets them. The trader's rule: **seeing no data at all is worse than
//! not being connected.**
//!
//! So the news is one word in the status bar, the resting report for every feed
//! problem there is, and **the popup** ([`draw_popup`]): the headline, the next
//! step and the two recovery controls, opened by clicking that word and by
//! nothing else.
//!
//! The two controls are [`Recovery::Reconnect`] and [`Recovery::Reload`], and
//! which of them is offered *first* is decided upstream from what the
//! application already knows (see `quantick_sources::stall`). The trader is never
//! asked to diagnose their own feed to press the right button.

use eframe::egui;
use quantick_appearance::chrome_widgets::{
    self, FEED_CAPTION_GAP_PX as CAPTION_GAP_PX, FEED_CAPTION_PT as CAPTION_PT,
    FEED_DOT_DIAMETER_PX as DOT_DIAMETER_PX, FEED_DOT_GAP_PX as DOT_GAP_PX,
    FEED_HEADLINE_PT as HEADLINE_PT, FEED_LINE_GAP_PX as LINE_GAP_PX, FEED_PAD_PX as PAD_PX,
    FEED_STEP_PT as STEP_PT, FeedPopup,
};
use quantick_appearance::scene::Ink;

use crate::scene_painter::{self, boxed, premultiplied};
use crate::theme;
pub use quantick_sources::notice_report::{NoticeAction, Report, Severity, report};
use quantick_sources::notice_report::{RELOAD_CAPTION, ROLL_CAPTION};
use quantick_sources::recovery::{Recovery, roll_label};

/// The word when the chart is not being fed: one word for several faults, which
/// leaves *why* to the popup one click away.
pub const OFFLINE_LABEL: &str = "offline";

/// The next step when the feed's own loop has gone back to "working" while the
/// chart holds offline: a fresh attempt is what a hand can add.
pub const HELD_NEXT_STEP: &str =
    "It is still retrying on its own; Reconnect starts a fresh attempt.";

/// Width of the popup, in pixels.
const POPUP_WIDTH_PX: f32 = 340.0;
/// Floor for the popup's text column, in pixels. A chart narrow enough to
/// drive this negative would otherwise wrap every word onto its own line, or
/// panic the layout; the popup is unreadable at that size either way, and this
/// keeps it merely cramped.
const MIN_TEXT_WIDTH_PX: f32 = 40.0;
/// Gap between the popup and the chip it opened from, in pixels.
const POPUP_GAP_PX: f32 = 8.0;
/// Preferred size of one recovery button, in pixels.
const BUTTON_SIZE_PX: egui::Vec2 = egui::vec2(108.0, 24.0);
/// Floor for a button's width, in pixels, on a chart too narrow for two of
/// them at full size. Below this the label is unreadable anyway; what this
/// protects is the layout, which must never compute a negative width.
const MIN_BUTTON_WIDTH_PX: f32 = 44.0;
/// Gap between the two recovery buttons, in pixels.
const BUTTON_SPACING_PX: f32 = 8.0;
/// Gap between the text above and the button row, in pixels.
const BUTTON_GAP_PX: f32 = 10.0;

/// Whether `QUANTICK_FEED_POPUP` asks the chart to open the popup.
///
/// The popup opens on a click and on nothing else, which is exactly the rule
/// a scripted run cannot follow: a capture has no pointer. So the hook stands
/// in for the click and for nothing else — what it opens is the popup a click
/// opens, drawn from the same report, closing the same ways.
///
/// Read once, at startup, so a run that goes on to click the chip is not
/// fighting an environment variable. It shows nothing on its own: the popup
/// draws only while there is an offline report to draw, so a capture pairs
/// this with `QUANTICK_FEED_STALL` — which is honest rather than awkward, a
/// popup about a healthy feed being a thing the application must never show.
#[must_use]
pub fn popup_open_from_env() -> bool {
    // A capture hook: compiled only with the scenario harness (or under test).
    #[cfg(any(feature = "harness", test))]
    {
        popup_open_from(quantick_feed::hooks::captured::var("QUANTICK_FEED_POPUP").as_deref())
    }
    #[cfg(not(any(feature = "harness", test)))]
    {
        false
    }
}

/// The rule the hook applies, separated from the reading of it.
///
/// Split so the rule can be tested without setting the real variable. A test
/// that set `QUANTICK_FEED_POPUP` would be setting it for every other test in
/// the process — `cargo test` runs them as threads — and the neighbour that
/// builds a `QuantickApp` reads exactly this variable in its constructor. The
/// failure would land on that neighbour, on a green branch, at random.
#[must_use]
#[cfg(any(feature = "harness", test))]
fn popup_open_from(value: Option<&str>) -> bool {
    value == Some("1")
}

/// Where every piece of the popup lands, measured once so drawing and hit
/// testing can never disagree about it.
struct Geometry {
    /// The popup's outline.
    popup: egui::Rect,
    /// Colour carrying the severity: the dot, the border.
    accent: egui::Color32,
    /// Wrap width of the popup's text column.
    text_width: f32,
    /// Measured height of the wrapped headline.
    headline_height: f32,
    /// The next step copy, when present.
    step_text: Option<String>,
    /// The button offered first, and what pressing it means.
    primary: (egui::Rect, Recovery),
    /// The other one.
    secondary: (egui::Rect, Recovery),
    /// The roll off an unlisted contract, on its own row above the pair.
    roll: Option<egui::Rect>,
}

/// Measure the popup for `report` inside `area`.
///
/// Text height depends on the fonts, so this needs a painter — but it takes no
/// other state, and both the drawing and the tests go through it.
fn geometry(
    painter: &egui::Painter,
    area: egui::Rect,
    chip: egui::Rect,
    report: &Report<'_>,
) -> Geometry {
    let palette = theme::get(painter.ctx());
    let accent = if report.needs_user {
        palette.loading_title()
    } else {
        palette.loading_meta()
    };

    // Wrap against the width the popup will actually have, not the width it
    // would like: on a narrow chart it is clamped, and text wrapped to the
    // unclamped width spills past its own border.
    let width = POPUP_WIDTH_PX.min(area.width());
    let text_width = (width - 2.0 * PAD_PX - DOT_DIAMETER_PX - DOT_GAP_PX).max(MIN_TEXT_WIDTH_PX);
    let wrap_height = |text: &str, size: f32| {
        painter
            .ctx()
            .fonts_mut(|f| {
                f.layout(
                    text.to_owned(),
                    palette.body_font(size),
                    egui::Color32::PLACEHOLDER,
                    text_width,
                )
            })
            .size()
            .y
    };
    let headline_height = wrap_height(report.headline, HEADLINE_PT);
    let step_text = report.next_step_text();
    let step_height = step_text
        .as_deref()
        .map_or(0.0, |step| LINE_GAP_PX + wrap_height(step, STEP_PT));
    let caption_height = wrap_height(RELOAD_CAPTION, CAPTION_PT);
    // As wide as its label, which names a contract of any length, and never
    // wider than the column: a clipped name is a roll to who knows where.
    let roll = report.roll_target().map(|target| {
        let font = egui::TextStyle::Button.resolve(&painter.ctx().global_style());
        let label = painter
            .ctx()
            .fonts_mut(|f| f.layout_no_wrap(roll_label(target), font, egui::Color32::PLACEHOLDER));
        let pad = 2.0 * painter.ctx().global_style().spacing.button_padding.x;
        let width = (label.size().x + pad).max(BUTTON_SIZE_PX.x);
        egui::vec2(width.min(text_width), BUTTON_SIZE_PX.y)
    });

    let half_column = ((text_width - BUTTON_SPACING_PX) / 2.0).max(1.0);
    let button_width = if half_column < MIN_BUTTON_WIDTH_PX {
        half_column
    } else {
        half_column.min(BUTTON_SIZE_PX.x)
    };
    let button_size = egui::vec2(button_width, BUTTON_SIZE_PX.y);

    let mut height = 2.0 * PAD_PX + headline_height + step_height;
    height += BUTTON_GAP_PX + button_size.y + CAPTION_GAP_PX + caption_height;
    height += roll.map_or(0.0, |size| size.y + BUTTON_SPACING_PX);

    let bottom = (chip.top() - POPUP_GAP_PX).max(area.top() + height);
    let popup = egui::Rect::from_min_size(
        egui::pos2(
            (chip.right() - width).max(area.left()),
            (bottom - height).max(area.top()),
        ),
        egui::vec2(width, height),
    );

    let text_left = popup.left() + PAD_PX + DOT_DIAMETER_PX + DOT_GAP_PX;
    let cursor = popup.top() + PAD_PX + headline_height + step_height;
    let roll = roll
        .map(|size| egui::Rect::from_min_size(egui::pos2(text_left, cursor + BUTTON_GAP_PX), size));
    let button_top = roll.map_or(cursor + BUTTON_GAP_PX, |roll| {
        roll.bottom() + BUTTON_SPACING_PX
    });
    let primary = egui::Rect::from_min_size(egui::pos2(text_left, button_top), button_size);
    let secondary = egui::Rect::from_min_size(
        egui::pos2(primary.right() + BUTTON_SPACING_PX, button_top),
        button_size,
    );

    Geometry {
        popup,
        accent,
        text_width,
        headline_height,
        step_text,
        primary: (primary, report.primary),
        secondary: (secondary, report.primary.other()),
        roll,
    }
}

/// Where the popup lands for `report` inside `area` — the outline only.
///
/// Test-only, like the `card_rect` before it. Production has no reason to ask:
/// [`draw_popup`] hands back the rectangle it already measured, so the frame
/// can tell a click *outside* the popup from one inside it without laying the
/// whole thing out a second time. What the tests want is the placement rule
/// measured rather than eyeballed, and that is worth a function the shipped
/// binary does not carry.
#[cfg(test)]
#[must_use]
pub fn popup_rect(
    painter: &egui::Painter,
    area: egui::Rect,
    chip: egui::Rect,
    report: &Report<'_>,
) -> egui::Rect {
    geometry(painter, area, chip, report).popup
}

/// Draw the popup above the chip in `area`. Call only while it is open.
///
/// Answers what was pressed *and where the popup landed*, because the caller
/// needs the rectangle to tell a click on the popup from a click that
/// dismisses it — and measuring it a second time would re-wrap three strings
/// on a path that runs every frame the chart is offline.
#[must_use]
pub fn draw_popup(
    ui: &mut egui::Ui,
    area: egui::Rect,
    chip: egui::Rect,
    report: &Report<'_>,
) -> (NoticeAction, egui::Rect) {
    let palette = theme::get(ui.ctx());
    let painter = ui.painter().clone();
    let Geometry {
        popup,
        accent,
        text_width,
        headline_height,
        step_text,
        primary,
        secondary,
        roll,
    } = geometry(&painter, area, chip, report);

    let _ = ui.interact(
        popup,
        ui.scope_id().with("feed_recovery_popup"),
        egui::Sense::click_and_drag(),
    );

    let (primary_rect, primary_recovery) = primary;
    let spec = FeedPopup {
        popup: boxed(popup),
        accent: Ink::Rgba(premultiplied(accent)),
        text_width,
        headline: report.headline,
        headline_height,
        step: step_text.as_deref(),
        caption: RELOAD_CAPTION,
        primary_bottom: primary_rect.bottom(),
    };
    let prims = chrome_widgets::feed_popup(&spec, &palette.resolved.typography);
    scene_painter::paint(&painter, egui::Pos2::ZERO, &prims, &palette);

    let mut action = NoticeAction::None;
    if let (Some(rect), Some(target)) = (roll, report.roll_target()) {
        let label = egui::RichText::new(roll_label(target)).color(palette.chip_ink());
        let button = ui.put(rect, egui::Button::new(label).fill(accent));
        if button.on_hover_text(ROLL_CAPTION).clicked() {
            action = NoticeAction::Roll(target.to_owned());
        }
    }
    let (fill, ink) = match roll {
        Some(_) => (palette.control(), palette.text_primary()),
        None => (accent, palette.chip_ink()),
    };
    let label = egui::RichText::new(primary_recovery.label()).color(ink);
    if ui
        .put(primary_rect, egui::Button::new(label).fill(fill))
        .on_hover_text(primary_recovery.cost())
        .clicked()
    {
        action = primary_recovery.into();
    }
    let (secondary_rect, secondary_recovery) = secondary;
    if ui
        .put(
            secondary_rect,
            egui::Button::new(secondary_recovery.label()).fill(palette.control()),
        )
        .on_hover_text(secondary_recovery.cost())
        .clicked()
    {
        action = secondary_recovery.into();
    }
    (action, popup)
}

#[cfg(any(feature = "harness", test))]
quantick_feed::hooks::declare_hooks![
    /// `=1`: the **recovery popup** the status word opens: the headline, the next step, `Reconnect`
    /// and `Reload` (the one that fixes this stall filled, the other beside it) and the caption
    /// saying what Reload costs. Pair it with `QUANTICK_FEED_STALL` — the popup draws only while
    /// there is an offline report to draw, and a popup about a healthy feed is a thing the
    /// application must never show, so the hook shows nothing on its own. It stands in for the
    /// click and for nothing else: what opens is the popup a click opens, from the same report,
    /// closing the same ways. Read once at startup, so a run that goes on to click the chip is not
    /// fighting an environment variable
    "QUANTICK_FEED_POPUP"
];

#[cfg(test)]
mod tests;
