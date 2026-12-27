//! The cmd-trading block of the ticket: the enable pill, the two key
//! bindings, the entry kind and the ruler's step.
//!
//! Widgets only. What a held key aims, which kind may rest where and how
//! far a notch walks are `quantick_paper::desk`'s; this draws the settings
//! that steer them and says, beside them, what they will do.

use eframe::egui;
use quantick_paper::PaperAccount as Core;
use quantick_paper::desk::Ruler;

use super::{CmdEntryKind, CmdModifier, CmdTradingSettings};
use crate::paper_chrome::{caption, display_decimal, pill_toggle};
use crate::theme;

/// The step field's width, the longest text it shows whole, and the room a
/// longer one gets beside itself.
const STEP_FIELD_PX: f32 = 52.0;
const STEP_TEXT_PX: f32 = 36.0;
const STEP_FIELD_PAD_PX: f32 = 24.0;

/// The cmd-trading block of the ticket. Returns whether anything changed,
/// so the host can persist and fan out.
pub(super) fn draw_cmd_trading_settings(
    ui: &mut egui::Ui,
    settings: &mut CmdTradingSettings,
    ruler: &mut Ruler,
    account: &Core,
) -> bool {
    let palette = theme::get(ui.ctx());
    let mut changed = false;
    ui.add_space(4.0);
    ui.label(caption(&palette, "CMD TRADING"));
    ui.horizontal_wrapped(|ui| {
        if pill_toggle(
            ui,
            "Enabled",
            settings.enabled,
            "hold a key over the chart: a dashed line shows exactly where the order \
             will rest, and the click places it",
        )
        .clicked()
        {
            settings.enabled = !settings.enabled;
            changed = true;
        }
        for (word, slot) in [("Buy", true), ("Sell", false)] {
            ui.label(egui::RichText::new(word).color(palette.text_muted()));
            let current = if slot { settings.buy } else { settings.sell };
            egui::ComboBox::from_id_salt(("cmd_trading_modifier", word))
                .width(64.0)
                .selected_text(current.label())
                .show_ui(ui, |ui| {
                    for modifier in CmdModifier::ALL {
                        if ui
                            .selectable_label(current == modifier, modifier.label())
                            .clicked()
                            && current != modifier
                        {
                            if slot {
                                settings.buy = modifier;
                            } else {
                                settings.sell = modifier;
                            }
                            changed = true;
                        }
                    }
                });
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.label(egui::RichText::new("Place").color(palette.text_muted()));
        let current = settings.kind;
        egui::ComboBox::from_id_salt("cmd_trading_entry_kind")
            .width(64.0)
            .selected_text(current.label())
            .show_ui(ui, |ui| {
                for kind in CmdEntryKind::ALL {
                    if ui.selectable_label(current == kind, kind.label()).clicked()
                        && current != kind
                    {
                        settings.kind = kind;
                        changed = true;
                    }
                }
            })
            .response
            .on_hover_text(
                "which order the aim places - auto takes whichever kind can rest at \
                 the price, limit and stop place only that one and show nothing where \
                 it cannot rest",
            );
        ui.label(egui::RichText::new("Step").color(palette.text_support()));
        // The empty field shows this instrument's own default as a hint,
        // so blank reads as "follows the instrument" rather than as
        // nothing. A tick is what the ladder speaks, and saying what one
        // is worth here is the only place the ticket ever does.
        let derived = account.derived_ruler_step();
        let tick = account.tick();
        let hint = display_decimal(derived);
        let shown = if ruler.step_text.is_empty() {
            &hint
        } else {
            &ruler.step_text
        };
        let font = egui::FontSelection::default().resolve(ui.style());
        let text = (ui.painter()).layout_no_wrap(shown.clone(), font, palette.text_primary());
        let width = if text.size().x > STEP_TEXT_PX {
            (text.size().x + STEP_FIELD_PAD_PX).min(ui.available_width())
        } else {
            STEP_FIELD_PX
        };
        let response = ui.add(
            egui::TextEdit::singleline(&mut ruler.step_text)
                .desired_width(width)
                .hint_text(hint),
        );
        if response.changed() {
            ruler.set_step_text(account.symbol());
            changed = true;
        }
        response.on_hover_text(format!(
            "how far one wheel notch walks the aim's stop and target, in points of \
             this instrument. One tick here is {}, so this instrument defaults to \
             {} a notch. Empty follows that default; saved per symbol.",
            display_decimal(tick),
            display_decimal(derived),
        ));
        ui.label(
            egui::RichText::new("pts")
                .color(palette.text_faint())
                .small(),
        );
    });
    for line in settings.guidance() {
        let colour = if line.warn {
            palette.amber()
        } else {
            palette.text_support()
        };
        ui.label(egui::RichText::new(line.text).color(colour));
    }
    changed
}

#[cfg(test)]
#[path = "cmd_tests.rs"]
mod cmd_tests;
