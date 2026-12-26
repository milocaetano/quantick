//! The strategy window's paint: Summary, Code and History pages over one
//! instance, with Arm, Save as and Duplicate. Which instance is open is
//! egui's view memory.

use eframe::egui;
use quantick_session::strategy_desk::DeskSent as Sent;
use quantick_shell_runtime::hand_calls::StrategyHand;
use quantick_shell_runtime::strategy_desk as desk;
use quantick_ui_model::strategy_desk::{NO_CODE, Page, StrategyWindow};

use crate::theme;

fn key() -> egui::Id {
    egui::Id::unique("strategy_window")
}

pub(super) fn open(ctx: &egui::Context, window: StrategyWindow) {
    ctx.data_mut(|data| data.insert_temp(key(), window));
    ctx.request_repaint();
}

/// Draw the open window over its instance as listed now; what it sent.
pub(super) fn show<H: StrategyHand + ?Sized>(host: &mut H, ctx: &egui::Context) -> Option<Sent> {
    #[cfg(any(feature = "harness", test))]
    hooked(host, ctx);
    let mut window: StrategyWindow = ctx.data(|data| data.get_temp(key()))?;
    desk::refresh_window(host, &mut window);
    if window.loading() {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
    let (mut keep, mut sent) = (true, None);
    egui::Window::new(window.title().to_owned())
        .id(key())
        .open(&mut keep)
        .default_width(crate::popup::window_width(ctx, 420.0))
        .show(ctx, |ui| sent = body(ui, &mut window));
    ctx.data_mut(|data| match keep {
        true => {
            data.insert_temp(key(), window);
        }
        false => data.remove::<StrategyWindow>(key()),
    });
    sent
}

fn body(ui: &mut egui::Ui, window: &mut StrategyWindow) -> Option<Sent> {
    let muted = theme::get(ui.ctx()).text_muted();
    ui.label(egui::RichText::new(window.description()).italics());
    if !window.readable() {
        return None;
    }
    ui.horizontal(|ui| {
        Page::ALL.map(|page| ui.selectable_value(&mut window.page, page, page.title()))
    });
    ui.separator();
    match (window.page, window.code()) {
        (Page::Summary, _) => {
            _ = egui::Grid::new("strategy_summary").show(ui, |ui| {
                for (name, value) in window.summary() {
                    ui.label(egui::RichText::new(name).color(muted));
                    ui.monospace(value);
                    ui.end_row();
                }
            })
        }
        (Page::Code, Some(code)) => {
            _ = egui::ScrollArea::vertical()
                .max_height(320.0)
                .show(ui, |ui| ui.monospace(code));
        }
        (Page::Code, None) => _ = ui.label(egui::RichText::new(NO_CODE).color(muted)),
        (Page::History, _) => history(ui, window.history()),
    }
    ui.separator();
    ui.horizontal(|ui| {
        let arm = ui.add_enabled(window.arms(), egui::Button::new("Arm"));
        let arm = arm.on_disabled_hover_text("only an ended strategy arms again");
        let duplicate = ui
            .button("Duplicate")
            .on_hover_text("arm a paused copy beside it");
        let saved = window.saves() && {
            ui.add(egui::TextEdit::singleline(&mut window.save_name).desired_width(140.0));
            ui.button("Save as…")
                .on_hover_text("keep this script in the library")
                .clicked()
        };
        (arm.clicked().then(|| window.arm()))
            .or_else(|| duplicate.clicked().then(|| window.duplicate()))
            .or_else(|| saved.then(|| window.save_as()))
    })
    .inner
}

/// A strip from the first loaded bar to the last fire, a mark at each fire.
fn history(ui: &mut egui::Ui, (caption, marks): (String, Vec<f32>)) {
    let palette = theme::get(ui.ctx());
    ui.label(caption);
    let size = egui::vec2(ui.available_width(), 28.0);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let prims = quantick_appearance::chrome_scene::signal_timeline(
        crate::scene_painter::boxed(rect),
        &marks,
    );
    crate::scene_painter::paint(&ui.painter_at(rect), egui::Pos2::ZERO, &prims, &palette);
}

/// `QUANTICK_STRATEGY_WINDOW=<summary|code|history>`: the window open on
/// that page over the first armed instance, once.
#[cfg(any(feature = "harness", test))]
fn hooked<H: StrategyHand + ?Sized>(host: &mut H, ctx: &egui::Context) {
    let done = egui::Id::unique("strategy_window_hooked");
    if let Some(page) = quantick_feed::hooks::captured::var("QUANTICK_STRATEGY_WINDOW")
        && ctx.data(|data| data.get_temp::<bool>(done)).is_none()
        && let Some(window) = desk::first_window(host, Page::parse(&page))
    {
        ctx.data_mut(|data| data.insert_temp(done, true));
        open(ctx, window);
    }
}

#[cfg(any(feature = "harness", test))]
quantick_feed::hooks::declare_hooks![
    /// `=<summary|code|history>`: the strategy window on that page, over the first armed instance
    "QUANTICK_STRATEGY_WINDOW"
];
