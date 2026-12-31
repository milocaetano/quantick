use eframe::egui;
use quantick_ui_model::plugin_settings_form::SecretText;

use super::secret_field;

/// Digits of a secret must not reach the bar type-ahead, which opens for
/// any focused widget that is not a text field.
#[test]
fn the_secret_field_counts_as_a_text_field() {
    let ctx = egui::Context::default();
    let id = egui::Id::unique("secret");
    let mut text = SecretText::default();
    ctx.memory_mut(|memory| memory.request_focus(id));
    let mut pass = ctx.run_ui(egui::RawInput::default(), |ui| {
        secret_field(ui, id, &mut text, "Password");
    });
    pass.textures_delta.clear();
    assert!(egui::TextEdit::load_state(&ctx, id).is_some());
}
