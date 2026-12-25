//! The appearance window: every candle and canvas setting the trader can
//! change, and the live preview under them.

use eframe::egui;

use crate::style::{
    CandleBodyMode, CandlePreset, CandleStyle, ChartStyle, MAX_CANDLE_GAP, MIN_CANDLE_GAP,
    WickColorMode,
};

use crate::theme::Palette;
use quantick_chart::candle_preview_scene::{PREVIEW_HEIGHT_PX, preview_scene};

/// What changed while drawing the appearance window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StylePanelResponse {
    /// At least one appearance value changed.
    pub changed: bool,
    /// A preset button was applied this frame.
    pub applied_preset: Option<CandlePreset>,
}

/// Draw every candle and canvas knob, and the live preview above them, into
/// `ui` — the body of the chart settings window's Candles tab, which owns the
/// window, its presets row and its Reset.
pub fn draw_style_contents(
    ui: &mut egui::Ui,
    style: &mut ChartStyle,
    surface: quantick_appearance::ChartSurface,
) -> StylePanelResponse {
    let mut response = StylePanelResponse::default();
    let paper = !surface.is_flow();
    let palette = if paper {
        crate::theme::get(ui.ctx())
    } else {
        crate::theme::surface(ui.ctx(), surface)
    };
    draw_preview(ui, style, &palette, paper);
    ui.separator();
    draw_body_settings(
        ui,
        &mut style.candles,
        &mut style.ownership,
        &mut response.changed,
        paper,
    );
    ui.separator();
    draw_outline_settings(
        ui,
        &mut style.candles,
        &mut style.ownership,
        &mut response.changed,
    );
    ui.separator();
    draw_wick_settings(
        ui,
        &mut style.candles,
        &mut style.ownership,
        &mut response.changed,
    );
    ui.separator();
    draw_live_settings(ui, &mut style.candles, &mut response.changed);
    ui.separator();
    draw_canvas_settings(ui, style, &mut response.changed);
    ui.separator();

    if ui
        .button("restore Order flow defaults")
        .on_hover_text("restore candle and canvas appearance only")
        .clicked()
    {
        *style = ChartStyle::default();
        style.apply_theme(&palette.resolved);
        response.changed = true;
        response.applied_preset = Some(CandlePreset::OrderFlow);
    }
    crate::theme::supporting_label(
        ui,
        "Appearance changes redraw the chart only; feeds and book capture stay untouched.",
    );
    response
}

pub fn draw_body_settings(
    ui: &mut egui::Ui,
    style: &mut CandleStyle,
    ownership: &mut quantick_chart::style::ChartColorOwnership,
    changed: &mut bool,
    pixel: bool,
) {
    ui.heading("Body");
    let previous_mode = style.body_mode;
    egui::ComboBox::from_id_salt("candle_body_mode")
        .selected_text(match style.body_mode {
            CandleBodyMode::Filled => "Filled",
            CandleBodyMode::OutlineOnly => "Outline only (no fill)",
        })
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut style.body_mode, CandleBodyMode::Filled, "Filled");
            ui.selectable_value(
                &mut style.body_mode,
                CandleBodyMode::OutlineOnly,
                "Outline only (no fill)",
            );
        });
    *changed |= style.body_mode != previous_mode;

    egui::Grid::new("candle_direction_colors")
        .num_columns(3)
        .spacing([14.0, 6.0])
        .show(ui, |ui| {
            ui.label("");
            ui.label("fill");
            ui.label("outline");
            ui.end_row();

            ui.label("Bull");
            *changed |= edit_color(ui, &mut style.bull_fill, &mut ownership.bull_fill);
            *changed |= edit_color(ui, &mut style.bull_outline, &mut ownership.bull_outline);
            ui.end_row();

            ui.label("Bear");
            *changed |= edit_color(ui, &mut style.bear_fill, &mut ownership.bear_fill);
            *changed |= edit_color(ui, &mut style.bear_outline, &mut ownership.bear_outline);
            ui.end_row();
        });

    if ui
        .add_enabled(
            style.body_mode == CandleBodyMode::Filled,
            egui::Slider::new(&mut style.fill_opacity, 0.0..=1.0)
                .text("fill opacity")
                .step_by(0.01),
        )
        .on_hover_text("lower values reveal heatmap liquidity through the candle")
        .changed()
    {
        ownership.fill_opacity = quantick_appearance::Inheritance::Explicit;
        *changed = true;
    }
    *changed |= ui
        .add(
            egui::Slider::new(&mut style.body_width_frac, 0.1..=1.0)
                .text("body width")
                .step_by(0.01),
        )
        .on_hover_text("how much of its slot a body fills; time charts only narrow TradingView's")
        .changed();
    *changed |= ui
        .add(
            egui::Slider::new(&mut style.gap_px, MIN_CANDLE_GAP..=MAX_CANDLE_GAP)
                .text("gap between candles px")
                .step_by(0.5),
        )
        .on_hover_text(
            "air kept between neighbouring candles at every zoom — \
             raise it if zoomed-out bars read as one solid band",
        )
        .changed();
    *changed |= ui
        .add_enabled(
            !pixel,
            egui::Slider::new(&mut style.corner_radius, 0.0..=8.0)
                .text("corner radius px")
                .step_by(0.25),
        )
        .on_disabled_hover_text("square whole-pixel candles here, as TradingView's")
        .changed();
    *changed |= ui
        .add(
            egui::Slider::new(&mut style.min_body_height, 1.0..=12.0)
                .text("minimum doji height px")
                .step_by(0.5),
        )
        .changed();
}

pub fn draw_outline_settings(
    ui: &mut egui::Ui,
    style: &mut CandleStyle,
    ownership: &mut quantick_chart::style::ChartColorOwnership,
    changed: &mut bool,
) {
    ui.heading("Outline");
    let slider =
        |value, range, text, step| egui::Slider::new(value, range).text(text).step_by(step);
    let opacity = slider(
        &mut style.outline_opacity,
        0.0..=1.0,
        "outline opacity",
        0.01,
    );
    *changed |= owned(ui.add(opacity), &mut ownership.outline_opacity);
    let width = slider(
        &mut style.outline_width,
        0.5..=4.0,
        "outline thickness px",
        0.05,
    );
    *changed |= owned(ui.add(width), &mut ownership.outline_width);
}

/// Whether a slider moved; one that did makes its value the trader's.
fn owned(response: egui::Response, owner: &mut quantick_appearance::Inheritance) -> bool {
    let changed = response.changed();
    if changed {
        *owner = quantick_appearance::Inheritance::Explicit;
    }
    changed
}

pub fn draw_wick_settings(
    ui: &mut egui::Ui,
    style: &mut CandleStyle,
    ownership: &mut quantick_chart::style::ChartColorOwnership,
    changed: &mut bool,
) {
    ui.heading("Wicks");
    *changed |= ui
        .checkbox(&mut style.show_wicks, "show upper and lower wicks")
        .changed();
    ui.add_enabled_ui(style.show_wicks, |ui| {
        let previous_mode = style.wick_color_mode;
        ui.horizontal(|ui| {
            ui.radio_value(
                &mut style.wick_color_mode,
                WickColorMode::MatchOutline,
                "match bull/bear outline",
            );
            ui.radio_value(&mut style.wick_color_mode, WickColorMode::Custom, "custom");
        });
        *changed |= style.wick_color_mode != previous_mode;
        if style.wick_color_mode == WickColorMode::Custom {
            ui.horizontal(|ui| {
                ui.label("wick colour");
                *changed |= edit_color(ui, &mut style.wick, &mut ownership.wick);
            });
        }
        let opacity = egui::Slider::new(&mut style.wick_opacity, 0.0..=1.0).text("wick opacity");
        *changed |= owned(ui.add(opacity.step_by(0.01)), &mut ownership.wick_opacity);
        *changed |= ui
            .add(
                egui::Slider::new(&mut style.wick_width, 0.5..=4.0)
                    .text("wick thickness px")
                    .step_by(0.05),
            )
            .changed();
    });
}

pub fn draw_live_settings(ui: &mut egui::Ui, style: &mut CandleStyle, changed: &mut bool) {
    ui.heading("Live candle");
    *changed |= ui
        .add(
            egui::Slider::new(&mut style.forming_opacity, 0.0..=1.0)
                .text("forming-candle opacity")
                .step_by(0.01),
        )
        .on_hover_text("multiplies body, outline and wick opacity while the candle is open")
        .changed();
}

pub fn draw_canvas_settings(ui: &mut egui::Ui, style: &mut ChartStyle, changed: &mut bool) {
    ui.heading("Canvas");
    *changed |= ui
        .checkbox(
            &mut style.canvas.background_enabled,
            "paint chart background",
        )
        .on_hover_text("disable to leave the plot canvas unpainted")
        .changed();
    ui.add_enabled_ui(style.canvas.background_enabled, |ui| {
        ui.horizontal(|ui| {
            ui.label("background");
            *changed |= edit_color(
                ui,
                &mut style.canvas.background,
                &mut style.ownership.background,
            );
        });
    });

    *changed |= ui
        .checkbox(
            &mut style.canvas.grid_enabled,
            "show price grid (horizontal)",
        )
        .changed();
    if ui
        .checkbox(
            &mut style.canvas.time_grid_enabled,
            "show time grid (vertical)",
        )
        .on_hover_text("a line at each time label")
        .changed()
    {
        style.ownership.time_grid = quantick_appearance::Inheritance::Explicit;
        *changed = true;
    }
    let any_grid = style.canvas.grid_enabled || style.canvas.time_grid_enabled;
    ui.add_enabled_ui(any_grid, |ui| {
        ui.horizontal(|ui| {
            ui.label("grid colour");
            *changed |= edit_color(ui, &mut style.canvas.grid, &mut style.ownership.grid);
        });
        *changed |= ui
            .add(
                egui::Slider::new(&mut style.canvas.grid_opacity, 0.0..=1.0)
                    .text("grid opacity")
                    .step_by(0.01),
            )
            .changed();
    });
}

/// The live preview, laid out by `quantick_chart::candle_preview_scene` on
/// whole device pixels for the time chart (`pixel`), else from geometry.
pub fn draw_preview(ui: &mut egui::Ui, style: &ChartStyle, palette: &Palette, pixel: bool) {
    ui.add_space(4.0);
    let width = ui.available_width().max(260.0);
    let size = egui::vec2(width, PREVIEW_HEIGHT_PX);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let ppp = pixel.then(|| ui.ctx().pixels_per_point());
    let bounds = crate::scene_painter::bounds(rect);
    let prims = preview_scene(bounds, style, &palette.resolved, ppp);
    let painter = ui.painter_at(rect);
    crate::scene_painter::paint(&painter, egui::Pos2::ZERO, &prims, palette);
}

fn edit_color(
    ui: &mut egui::Ui,
    rgb: &mut [u8; 3],
    ownership: &mut quantick_appearance::Inheritance,
) -> bool {
    let changed = ui.color_edit_button_srgb(rgb).changed();
    if changed {
        *ownership = quantick_appearance::Inheritance::Explicit;
    }
    changed
}
