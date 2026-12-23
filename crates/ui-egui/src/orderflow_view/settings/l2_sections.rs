//! The L2 dock tab's sections, one view component each.
//!
//! Every section borrows exactly the settings it edits and draws them in one
//! `show`; the tab composes them in order and commits whatever changed once.

use eframe::egui;
use quantick_chart::flow_words::health_words::{BOOK_NOW_HOVER, BookHealthWords};
use quantick_orderflow::config::theme::PaletteChoice;
use quantick_orderflow::engine::BookPublished;
use quantick_orderflow::{DisplayGrouping, HeatColours, HeatModel, HeatmapConfig, IntensityMode};
use rust_decimal::Decimal;
use rust_decimal::prelude::{FromPrimitive as _, ToPrimitive as _};

use crate::panel_chrome;

/// A named picker of one of `choices`, showing `shown` while closed.
fn choice<T: PartialEq, L: Into<egui::WidgetText>>(
    ui: &mut egui::Ui,
    name: &str,
    shown: impl Into<egui::WidgetText>,
    value: &mut T,
    choices: impl IntoIterator<Item = (T, L)>,
) {
    ui.label(name);
    egui::ComboBox::from_id_salt(("l2", name))
        .selected_text(shown)
        .show_ui(ui, |ui| {
            for (choice, label) in choices {
                ui.selectable_value(value, choice, label);
            }
        });
}

/// Colours, colour theme, display grouping, brightness and quiet-liquidity gamma.
pub(super) struct LiquidityRangesSection<'a> {
    pub(super) config: &'a mut HeatmapConfig,
}

impl LiquidityRangesSection<'_> {
    pub(super) fn show(self, ui: &mut egui::Ui) {
        let config = self.config;
        panel_chrome::caption(ui, "liquidity ranges");
        ui.horizontal(|ui| {
            let shown = config.heat_colours_label();
            let colours = HeatColours::ALL.iter().map(|&it| (Some(it), it.label()));
            choice(ui, "colours", shown, &mut config.heat_colours, colours);
            let mut model = config.heat_model();
            let models = HeatModel::ALL.map(|it| (it, it.label()));
            choice(ui, "model", model.label(), &mut model, models);
            config.set_heat_model(model);
        });
        ui.small(config.heat_model().words());
        ui.horizontal(|ui| {
            let (shown, themes) = (config.palette.label(), PaletteChoice::SELECTABLE);
            let themes = themes.into_iter().map(|it| (it, it.label()));
            choice(ui, "theme", shown, &mut config.palette, themes);
        });
        ui.horizontal(|ui| {
            let (value, choices) = (&mut config.display_grouping, DisplayGrouping::choices());
            choice(ui, "display range", value.label(), value, choices);
        });
        match &mut config.display_grouping {
            DisplayGrouping::Adaptive { target_rows } => {
                ui.add(
                    egui::Slider::new(target_rows, 40..=400)
                        .text("target screen rows")
                        .logarithmic(true),
                )
                .on_hover_text(
                    "automatically widens price ranges as you zoom out; history stays intact",
                );
            }
            DisplayGrouping::Multiple(multiple)
                if !DisplayGrouping::MULTIPLES.contains(multiple) =>
            {
                ui.add(
                    egui::DragValue::new(multiple)
                        .range(1..=1_000_000)
                        .prefix("custom multiple "),
                );
            }
            DisplayGrouping::Native | DisplayGrouping::Multiple(_) => {}
        }
        ui.small("Display grouping is instant and non-destructive; it never restarts L2 capture.");
        ui.add(egui::Slider::new(&mut config.opacity, 0.05..=1.0).text("brightness"));
        ui.add(egui::Slider::new(&mut config.gamma, 0.25..=2.0).text("quiet liquidity"));
    }
}

/// One switch per legend entry; display-only.
pub(super) struct VisualLayersSection<'a> {
    pub(super) config: &'a mut HeatmapConfig,
}

impl VisualLayersSection<'_> {
    pub(super) fn show(self, ui: &mut egui::Ui) {
        let config = self.config;
        panel_chrome::caption(ui, "visual layers");
        ui.small(
            "One switch per legend entry. Display-only: capture keeps running and \
             history keeps accumulating, so a layer switched back on repaints the \
             past it kept recording.",
        );
        ui.checkbox(&mut config.show_liquidity, "liquidity")
            .on_hover_text("the resting-liquidity heat cells");
        ui.checkbox(&mut config.show_buy_aggressions, "buy aggression")
            .on_hover_text(
                "buy-side bubbles; needs the aggression layer on (toolbar). Hiding one \
                 side never rescales the other",
            );
        ui.checkbox(&mut config.show_sell_aggressions, "sell aggression")
            .on_hover_text(
                "sell-side bubbles; needs the aggression layer on (toolbar). Hiding one \
                 side never rescales the other",
            );
        ui.checkbox(
            &mut config.show_aligned_depletion,
            "aggression-aligned depletion",
        )
        .on_hover_text("depletion markers where a factual trade matches a factual L2 reduction");
        ui.checkbox(
            &mut config.show_unattributed_reductions,
            "L2 reduction (unattributed)",
        )
        .on_hover_text(
            "depth-only reductions and their fading withdrawal tails; with both \
             depletion layers off, bubbles also lose their consumption marks",
        );
        ui.checkbox(&mut config.show_gaps, "L2 gap").on_hover_text(
            "dashed boundaries around intervals with no depth coverage; the stretch \
             older than this session's capture is marked by its boundary alone",
        );
    }
}

/// How a trade is matched to a reduction, and which pulls are noise.
pub(super) struct LiquidityResponseSection<'a> {
    pub(super) config: &'a mut HeatmapConfig,
}

impl LiquidityResponseSection<'_> {
    pub(super) fn show(self, ui: &mut egui::Ui) {
        let config = self.config;
        panel_chrome::caption(ui, "liquidity response");
        ui.add_enabled(
            config.liquidity_events_enabled(),
            egui::Slider::new(&mut config.liquidity_correlation_ms, 25..=1_000)
                .text("matching window ms")
                .logarithmic(true),
        )
        .on_hover_text(
            "time/price window used to associate a factual trade with a factual L2 reduction",
        );
        ui.add_enabled(
            config.show_unattributed_reductions,
            egui::Slider::new(&mut config.min_unattributed_reduction, 0.0..=1.0)
                .text("min unattributed pull"),
        )
        .on_hover_text(
            "hide unattributed (depth-only) reductions smaller than this fraction of the level; aggression-aligned bites always show",
        );
        ui.add_enabled(
            config.show_unattributed_reductions,
            egui::Slider::new(&mut config.min_unattributed_pull_share, 0.0..=1.0)
                .text("min pull vs walls"),
        )
        .on_hover_text(
            "hide unattributed pulls smaller than this share of the visible full-intensity liquidity (P99); a deep pull of a tiny level is noise, of a wall it is the story",
        );
        ui.small(
            "Association is evidence, not causality: depth updates can also contain pulls or replacements.",
        );
    }
}

/// Retention, intensity scale, the legend switch and the capture bucket.
///
/// The capture bucket is edited as a draft and applied only by its button,
/// because applying it restarts capture.
pub(super) struct ScaleHistorySection<'a> {
    pub(super) config: &'a mut HeatmapConfig,
    pub(super) capture_grouping_draft: &'a mut f64,
}

impl ScaleHistorySection<'_> {
    pub(super) fn show(self, ui: &mut egui::Ui) {
        let config = self.config;
        panel_chrome::caption(ui, "scale & history");
        let held = ui.id().with("retention");
        let set = config.retention_ms as f64 / 60_000.0;
        let mut minutes = ui.data(|data| data.get_temp(held)).unwrap_or(set);
        let slider = egui::Slider::new(&mut minutes, 1.0..=1_440.0).logarithmic(true);
        let hand = ui.add(slider.text("retention min").update_while_editing(false));
        // A lower retention erases recorded book: only the value let go applies.
        if hand.dragged() {
            ui.data_mut(|data| data.insert_temp(held, minutes));
        } else {
            ui.data_mut(|data| data.remove::<f64>(held));
            if hand.drag_stopped() || hand.changed() {
                config.retention_ms = (minutes * 60_000.0) as i64;
            }
        }
        let mut automatic = matches!(config.intensity_mode, IntensityMode::BookScale);
        ui.checkbox(&mut automatic, "auto intensity (book scale)");
        if automatic {
            config.intensity_mode = IntensityMode::BookScale;
        } else {
            let mut maximum = match config.intensity_mode {
                IntensityMode::Fixed(value) => value.to_f64().unwrap_or(1.0),
                IntensityMode::BookScale => 1.0,
            };
            ui.add(
                egui::DragValue::new(&mut maximum)
                    .range(0.000_000_01..=1_000_000_000.0)
                    .speed(1.0)
                    .prefix("full qty "),
            );
            config.intensity_mode = IntensityMode::Fixed(
                Decimal::from_f64(maximum.max(0.000_000_01)).unwrap_or(Decimal::ONE),
            );
        }
        ui.checkbox(&mut config.show_legend, "show chart legend");

        let draft = self.capture_grouping_draft;
        ui.collapsing("advanced · capture resolution", |ui| {
            ui.horizontal(|ui| {
                ui.label("base price bucket");
                ui.add(
                    egui::DragValue::new(&mut *draft)
                        .range(0.000_000_01..=1_000_000.0)
                        .speed(0.01),
                );
            });
            let candidate = Decimal::from_f64(draft.max(0.000_000_01))
                .unwrap_or(Decimal::new(1, 2));
            if ui
                .add_enabled(
                    candidate != config.price_grouping,
                    egui::Button::new("apply base resolution & resync"),
                )
                .clicked()
            {
                config.price_grouping = candidate;
            }
            ui.small(
                "Changing the capture bucket requires a fresh snapshot and clears retained L2 history.",
            );
        });
    }
}

/// Read-only: what the live book and the capture look like right now.
pub(super) struct BookHealthSection<'a> {
    pub(super) published: &'a BookPublished,
}

impl BookHealthSection<'_> {
    pub(super) fn show(self, ui: &mut egui::Ui) {
        let words = BookHealthWords::of(self.published);
        ui.label(words.levels);
        if let Some(now) = words.book_now {
            ui.label(now).on_hover_text(BOOK_NOW_HOVER);
        }
        if let Some(ladder) = words.ladder {
            ui.small(ladder);
        }
        ui.label(words.retained);
        ui.label(words.range);
    }
}

#[cfg(test)]
#[path = "l2_sections_tests.rs"]
mod l2_sections_tests;
