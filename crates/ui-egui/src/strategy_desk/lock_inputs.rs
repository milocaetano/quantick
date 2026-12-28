//! The form of a lock script's inputs, painted from
//! `quantick_ui_model::lock_inputs_form` with the indicator settings' rows.

use eframe::egui;
use quantick_shell_runtime::hand_calls::{StrategyHand, settle_lock_inputs};
use quantick_shell_runtime::lock_inputs as locks;
use quantick_ui_model::lock_inputs_form::{
    ASSET_LOCKED, EVERY_ASSET, LockInputsForm, RESET, RESET_ASSET_HOVER, RESET_HOVER,
};

use crate::indicator_panel::{input_row, sections};
use crate::theme;

/// Paint the open form, if any, and send what its Apply asks.
pub(super) fn show<H: StrategyHand + ?Sized>(host: &mut H, ctx: &egui::Context) {
    let Some(mut form) = locks::shown(host) else {
        return;
    };
    let id = egui::Id::unique("lock-inputs");
    let (mut open, mut pressed) = (true, [false; 2]);
    crate::popup::centred(egui::Window::new(form.title()), id, ctx)
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .show(ctx, |ui| pressed = body(ui, &mut form));
    let [apply, close] = pressed;
    let open = open && !close && !crate::popup::take_escape(ctx, id);
    settle_lock_inputs(host, form, open, apply);
}

/// The values and the buttons; whether Apply and Close were pressed.
fn body(ui: &mut egui::Ui, form: &mut LockInputsForm) -> [bool; 2] {
    let palette = theme::get(ui.ctx());
    if !form.assets().is_empty() {
        assets(ui, form);
        ui.separator();
    }
    let specs = form.specs().to_vec();
    // The rest of the window, its title and buttons, stays on the screen.
    let room = (ui.ctx().content_rect().height() - 240.0).max(120.0);
    let list = egui::ScrollArea::vertical().max_height(room);
    list.show(ui, |ui| {
        sections(ui, "lock-inputs-grid", 3, &specs, |ui, at, label| {
            let Some((mut value, kept)) = form.values(at) else {
                return;
            };
            let (unit, hint) = form.details(at);
            let title = ui.add_enabled_ui(form.editable(at), |ui| ui.label(label));
            if let Some(hint) = hint {
                let title = title.inner.on_hover_text(hint);
                title.on_disabled_hover_text(hint);
            }
            ui.add_enabled_ui(form.editable(at), |ui| {
                let by_hand = egui::SliderClamping::Edits;
                input_row(ui, &specs[at], &mut value, &kept, by_hand);
            });
            ui.label(egui::RichText::new(unit.unwrap_or_default()).color(palette.text_muted()));
            form.edit(at, value);
        });
    });
    if let Some(error) = &form.error {
        ui.colored_label(palette.sell(), error);
    }
    if let Some(note) = form.note() {
        ui.label(
            egui::RichText::new(note)
                .small()
                .color(palette.text_muted()),
        );
    }
    ui.separator();
    ui.horizontal(|ui| {
        let apply = ui.add_enabled(form.dirty(), egui::Button::new("Apply"));
        let one_asset = form.asset().is_some();
        let hover = if one_asset {
            RESET_ASSET_HOVER
        } else {
            RESET_HOVER
        };
        if ui.button(RESET).on_hover_text(hover).clicked() {
            form.reset();
        }
        [apply.clicked(), ui.button("Close").clicked()]
    })
    .inner
}

/// Whose values are shown: every asset's, or one asset's own.
fn assets(ui: &mut egui::Ui, form: &mut LockInputsForm) {
    let mut asset = form.asset().map(str::to_owned);
    let shown = ui.add_enabled_ui(!form.dirty(), |ui| {
        egui::ComboBox::from_id_salt("lock-inputs-asset")
            .selected_text(asset.as_deref().unwrap_or(EVERY_ASSET))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut asset, None, EVERY_ASSET);
                for known in form.assets() {
                    ui.selectable_value(&mut asset, Some(known.clone()), known);
                }
            });
    });
    shown.response.on_disabled_hover_text(ASSET_LOCKED);
    form.choose(asset);
}
