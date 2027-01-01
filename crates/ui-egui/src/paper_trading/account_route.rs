//! The account route in the window: the Trading panel's `Account` block,
//! and the hooks that stage it.
//!
//! Every decision is `quantick_paper::route`'s `BrokerSession`, over the
//! tabs `quantick_shell_runtime::workspace_runtime::RouteTabs` lends. This
//! paints the session's [`Sheet`] and hands each press back as a
//! [`RoutePress`].

use eframe::egui;
use egui_phosphor::regular::{CARET_DOWN, LOCK_SIMPLE};
use quantick_paper::plugin_api::top_bar::Tone;
use quantick_paper::route::{KillNotice, RoutePress, RouteTone, RowState, Sheet};
use quantick_ui_model::lamps::rgb;

/// The scene the launch asked for (`QUANTICK_ACCOUNT_*`), over a fake
/// bridge whose position opens at the chart's first print, `mark`.
#[cfg(any(feature = "harness", test))]
pub(crate) fn staged(
    mark: Option<rust_decimal::Decimal>,
    config: &quantick_stores::config::AppConfig,
) -> Option<quantick_paper::route::Staged> {
    let hooks = [
        "QUANTICK_ACCOUNT_ROUTE",
        "QUANTICK_ACCOUNT_LIST",
        "QUANTICK_ACCOUNT_HOLD",
    ];
    let [route, list, hold] = hooks.map(quantick_feed::hooks::captured::var);
    let magic = config.broker.metatrader.magic;
    let values = [route.as_deref(), list.as_deref(), hold.as_deref()];
    quantick_paper::route::Scene::stage(values, mark, |demo, entry| {
        quantick_feed::hooks::staged_broker(demo, magic, entry)
    })
}

/// The colour a tone wears, or the panel's own ink.
pub(crate) fn tone_color(tone: RouteTone, ink: egui::Color32) -> egui::Color32 {
    tone.rgb()
        .map_or(ink, |[r, g, b]| egui::Color32::from_rgb(r, g, b))
}

/// The kill switch in the Trading panel, on the trading lock's red, and the
/// row held to clear it.
pub(crate) fn draw_kill(ui: &mut egui::Ui, kill: &KillNotice) -> Option<RoutePress> {
    let [r, g, b] = rgb(Tone::Stop, ui.visuals().dark_mode).unwrap_or_default();
    let frame = egui::Frame::popup(ui.style()).fill(egui::Color32::from_rgb(r, g, b));
    frame.shadow(egui::Shadow::NONE).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let words = egui::RichText::new(&kill.sentence).strong();
        ui.label(words.color(egui::Color32::WHITE));
    });
    let row = kill.row.as_ref()?;
    let palette = crate::theme::get(ui.ctx());
    let group = egui::Frame::group(ui.style()).fill(palette.control());
    let row_ui = |ui: &mut egui::Ui| paint_row(ui, row, &palette);
    let response = group.inner_margin(0.0).show(ui, row_ui).inner;
    // The left button of the window in front, on the row as it lies now.
    let (pressed, down) = ui.input(|input| {
        let on_row =
            (input.pointer.interact_pos()).is_some_and(|at| response.interact_rect.contains(at));
        let ours = input.focused && on_row && input.pointer.primary_down();
        // Where it went down, not where the frame left the pointer: egui gives
        // a press dragged here within one long frame to the row.
        let pressed = |event: &egui::Event| match event {
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                ..
            } => Some(response.interact_rect.contains(*pos)),
            _ => None,
        };
        let pressed_here = input.events.iter().rev().find_map(pressed);
        (pressed_here.unwrap_or(false), ours)
    });
    let held = down && response.contains_pointer() && response.is_pointer_button_down_on();
    let press = row.clear_press(pressed, held);
    if press.is_some() {
        ui.ctx().request_repaint();
    }
    press
}

/// The Trading panel's first row, `Account`, and the list it opens inside
/// the panel. Answers what was pressed.
pub(crate) fn draw_route_block(ui: &mut egui::Ui, sheet: &Sheet) -> Option<RoutePress> {
    let palette = crate::theme::get(ui.ctx());
    let ink = tone_color(sheet.tone, palette.text_primary());
    let mut press = None;
    // The same gap under the panel's title as the position card has.
    ui.add_space(4.0);
    super::shape::field_row(ui, sheet.selector_label, None, |ui| {
        let caret = [CARET_DOWN, LOCK_SIMPLE][usize::from(sheet.locked)];
        let face = format!("{}{}", sheet.notice.dot.mark(), sheet.selector);
        // Bordered and inset as the panel's other fields; a route with a
        // colour of its own keeps it.
        ui.spacing_mut().button_padding.x = 10.0;
        let stroke = match sheet.tone.rgb() {
            Some(_) => egui::Stroke::new(1.0_f32, ink.gamma_multiply(0.8)),
            None => ui.visuals().widgets.inactive.bg_stroke,
        };
        let selector = egui::Button::new(egui::RichText::new(face).color(ink).strong())
            .right_text(egui::RichText::new(caret).color(ink))
            .stroke(stroke)
            .min_size(egui::vec2(ui.available_width(), super::shape::FIELD_HEIGHT));
        if ui.add(selector).clicked() {
            press = Some(RoutePress::ToggleList);
        }
    });
    if let Some((line, ack)) = &sheet.reconcile {
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new(line).color(palette.text_muted()));
            if let Some(revision) = ack
                && ui.small_button("Acknowledge").clicked()
            {
                press = Some(RoutePress::AckReconcile(*revision));
            }
        });
    }
    if sheet.protect_again && ui.small_button("Set stop again").clicked() {
        press = Some(RoutePress::ProtectAgain);
    }
    if !sheet.open {
        return press;
    }
    egui::Frame::group(ui.style())
        .fill(palette.control())
        .show(ui, |ui| {
            for row in &sheet.rows {
                press = draw_row(ui, row, &palette).or(press);
            }
            if let Some(footer) = &sheet.footer {
                ui.label(egui::RichText::new(footer).color(palette.text_muted()));
            }
            if sheet.leave_prompt {
                ui.label(quantick_paper::route::LEAVE_PROMPT);
                ui.horizontal(|ui| {
                    for (label, leave) in quantick_paper::route::LEAVE_CHOICES {
                        if ui.button(label).clicked() {
                            press = Some(RoutePress::Leave(leave));
                        }
                    }
                });
            }
        });
    press
}

/// One account row, and what was pressed on it.
fn draw_row(
    ui: &mut egui::Ui,
    row: &quantick_paper::route::AccountRow,
    palette: &crate::theme::Palette,
) -> Option<RoutePress> {
    let response = paint_row(ui, row, palette);
    row.press(response.clicked(), response.is_pointer_button_down_on())
}

/// Title and hint, the facts under them, and a hold sweeping across the row
/// while it is pressed.
fn paint_row(
    ui: &mut egui::Ui,
    row: &quantick_paper::route::AccountRow,
    palette: &crate::theme::Palette,
) -> egui::Response {
    let muted = palette.text_muted();
    let title_ink = if row.state == RowState::Off {
        muted
    } else {
        tone_color(row.tone, palette.text_primary())
    };
    let inner = egui::Frame::NONE
        .fill(if row.state == RowState::Selected {
            palette.chrome()
        } else {
            egui::Color32::TRANSPARENT
        })
        .inner_margin(egui::Margin::symmetric(6, 4))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(&row.title).strong().color(title_ink));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(egui::RichText::new(&row.hint).small().color(muted));
                });
            });
            for sub in &row.subs {
                ui.label(egui::RichText::new(sub).small().monospace().color(muted));
            }
        });
    let rect = inner.response.rect;
    if let Some(progress) = row.progress {
        let rgb = row.tone.rgb().unwrap_or([0x80, 0x80, 0x80]);
        let prims = quantick_appearance::paper::confirm_sweep(
            crate::scene_painter::boxed(rect),
            progress,
            rgb,
        );
        crate::scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &prims, palette);
        ui.ctx().request_repaint();
    }
    let id = ui.scope_id().with(("account_row", &row.title));
    ui.interact(rect, id, egui::Sense::click_and_drag())
}

#[cfg(any(feature = "harness", test))]
quantick_feed::hooks::declare_hooks![
    /// `=<0..1>`: the REAL row **held** at that fraction, never arming; stages a REAL account over
    /// the fake bridge.
    "QUANTICK_ACCOUNT_HOLD",
    /// `=1`: the Trading panel's **account list** open under `Account`. Needs `[broker.metatrader]
    /// enabled`; opening it builds the broker venue: use a scratch `exec_port` or
    /// `QUANTICK_ACCOUNT_ROUTE`.
    "QUANTICK_ACCOUNT_LIST",
    /// `=<demo|real|lost|sim|idle>`: a **broker route staged over the fake bridge** at the first
    /// print: an account with an own protected long and buy limit, armed as a trader would (`demo`,
    /// `real`); `lost` then drops the link; `sim` stays on the simulator; `idle` neither arms nor
    /// stands the tape in for a live one, so a replay shows the selector locked.
    "QUANTICK_ACCOUNT_ROUTE"
];
