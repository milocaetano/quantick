//! The one call that dresses egui in the palette above.

use eframe::egui;

use super::{Palette, active_tint};
use quantick_appearance::FontRole;

/// Point egui's own widgets at the tokens, so combos, sliders and windows
/// drawn anywhere in the app match the chrome without per-call overrides.
pub fn apply(ctx: &egui::Context) {
    super::sync(ctx, &quantick_appearance::Appearance::default());
}

pub(super) fn apply_palette(ctx: &egui::Context, palette: &Palette, typography_changed: bool) {
    let mut style = (*ctx.global_style()).clone();
    if typography_changed {
        for (style_name, role) in [
            (egui::TextStyle::Heading, FontRole::Heading),
            (egui::TextStyle::Body, FontRole::Body),
            (egui::TextStyle::Button, FontRole::Button),
            (egui::TextStyle::Monospace, FontRole::Monospace),
            (egui::TextStyle::Small, FontRole::Small),
        ] {
            style.text_styles.insert(style_name, palette.font(role));
        }
    }
    // Tooltips wait a beat (350 ms) so a sweep across the tool rail does not
    // flash a trail of labels.
    style.interaction.tooltip_delay = 0.35;
    style.spacing.interact_size.y = palette.layout(18.0);
    let visuals = &mut style.visuals;
    *visuals = if palette.resolved.dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    visuals.panel_fill = palette.chrome();
    visuals.window_fill = palette.chrome();
    visuals.window_stroke = egui::Stroke::new(1.0_f32, palette.border());
    visuals.extreme_bg_color = palette.inset();
    visuals.faint_bg_color = palette.inset();
    visuals.widgets.noninteractive.bg_fill = palette.chrome();
    visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0_f32, palette.border());
    visuals.widgets.noninteractive.fg_stroke.color = palette.text_muted();
    visuals.widgets.inactive.bg_fill = palette.control();
    visuals.widgets.inactive.weak_bg_fill = palette.control();
    visuals.widgets.inactive.fg_stroke.color = palette.text_primary();
    visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0_f32, palette.control_edge());
    visuals.widgets.hovered.bg_fill = palette.hover_fill();
    visuals.widgets.hovered.weak_bg_fill = palette.hover_fill();
    visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0_f32, palette.border());
    visuals.widgets.hovered.fg_stroke.color = palette.text_primary();
    visuals.widgets.active.bg_fill = active_tint(palette.accent());
    visuals.widgets.active.weak_bg_fill = active_tint(palette.accent());
    visuals.widgets.active.fg_stroke.color = palette.text_primary();
    visuals.widgets.open.bg_fill = palette.control();
    visuals.widgets.open.weak_bg_fill = palette.control();
    visuals.widgets.open.fg_stroke.color = palette.text_primary();
    visuals.selection.bg_fill = active_tint(palette.accent());
    visuals.selection.stroke = egui::Stroke::new(1.0_f32, palette.accent());
    visuals.hyperlink_color = palette.accent();
    visuals.code.bg_color = palette.widget_code();
    visuals.warn_fg_color = palette.widget_warn();
    visuals.error_fg_color = palette.widget_error();
    visuals.text_cursor.stroke.color = palette.widget_cursor();
    visuals.window_shadow.color = palette.widget_shadow();
    visuals.popup_shadow.color = palette.widget_shadow();
    visuals.widgets.noninteractive.weak_bg_fill = palette.widget_noninteractive();
    visuals.widgets.active.bg_stroke.color = palette.widget_active_border();
    visuals.widgets.open.bg_stroke.color = palette.widget_open_border();
    pin_egui_0_29(&mut style);
    ctx.set_global_style(style);
    // 0.29 let a field go on any press outside it; 0.38 waits for a click, so
    // a drag on the chart would leave a typed size uncommitted and focused.
    ctx.options_mut(|o| o.input_options.surrender_focus_on = egui::SurrenderFocusOn::Presses);
}

/// The egui 0.29 values of every default 0.38 changed, so the upgrade shows
/// nothing new. Font rasterisation (Skrifa since 0.32) cannot be pinned.
pub(super) fn pin_egui_0_29(style: &mut egui::Style) {
    style.animation_time = 1.0 / 12.0;
    style.interaction.resize_grab_radius_side = 5.0;
    let spacing = &mut style.spacing;
    spacing.item_spacing = egui::vec2(8.0, 3.0);
    spacing.button_padding = egui::vec2(4.0, 1.0);
    // 0.31 draws a frame's stroke inside it: one point less margin keeps
    // windows and menus their 0.29 size around their content.
    spacing.window_margin = egui::Margin::same(5);
    spacing.menu_margin = egui::Margin::same(5);
    spacing.scroll.fade.strength = 0.0;
    spacing.scroll.kinetic.rubber_band = false;
    let visuals = &mut style.visuals;
    visuals.text_options.color_transfer_function =
        egui::epaint::FontColorTransferFunction::Gamma(0.55);
    visuals.weak_text_color = Some(visuals.gray_out(visuals.text_color()));
    visuals.handle_shape = egui::style::HandleShape::Circle;
    let widgets = &mut visuals.widgets;
    for (state, radius, expansion) in [
        (&mut widgets.noninteractive, 2, 0.0),
        (&mut widgets.inactive, 2, 0.0),
        (&mut widgets.hovered, 3, 1.0),
        (&mut widgets.active, 2, 1.0),
        (&mut widgets.open, 2, 0.0),
    ] {
        state.corner_radius = egui::CornerRadius::same(radius);
        state.expansion = expansion;
    }
}

#[cfg(test)]
mod tests;
