//! Wrapping 28 px status rows: provenance, data honesty and frame performance.
//! Readings over their thresholds use `warn`.
//! The feed word opens the recovery popup; a desync pause offers Reconnect
//! beside the tape cell. See [`quantick_chart::connection_state`] and
//! [`crate::feed_notice`]. Values arrive in a precomputed [`StatusModel`].

use eframe::egui;
use egui_phosphor::regular as icons;

use crate::feed_notice::NoticeAction;
use crate::scene_painter::{self, FontMeasure};
use crate::theme;
use quantick_appearance::Token;
use quantick_appearance::chrome_scene;
use quantick_appearance::scene::Ink;
use quantick_chart::connection_state::StatusWord;
use quantick_chart_interaction::frame_stats::perf_readout;
use quantick_engine::civil::TzOffset;
use quantick_orderflow as orderflow;
use quantick_paper::plugin_api::top_bar::Tone;
use quantick_replay::recorder::RecState;
use quantick_shell_runtime::metrics;
use quantick_sources::timing::FeedLatency;
use quantick_ui_model::lamps::rgb;

/// Height of the status line, in pixels (§5 zone 7).
pub const STATUS_BAR_HEIGHT: f32 = 28.0;
/// Gap between neighbouring cells on the line, in pixels.
const CELL_SPACING_PX: f32 = 8.0;

/// The status cell a session that writes no store wears for its whole run.
pub const SAVES_OFF_LABEL: &str = "SAVES OFF";

/// Everything the bar shows this frame, precomputed by the app.
pub struct StatusModel {
    /// Display name of the venue (or the session, while replaying).
    pub venue: String,
    /// The streamed symbol.
    pub symbol: String,
    /// Replay speed/progress while a recording plays, `None` when live.
    pub replay: Option<ReplayFigures>,
    /// Exchange-to-screen delay observed when the newest trade arrived; `None`
    /// before the first live trade or while replaying (a recording has no lag
    /// to report).
    /// How late the newest print was when it reached the UI, as observed
    /// when it arrived. Frozen between prints — see [`tape_text`].
    pub feed_arrival_ms: Option<i64>,
    /// Wall clock minus the newest event's own timestamp, recomputed every
    /// frame. This is what catches a transport that stays open and stops
    /// delivering, which no error and no connection state reports.
    pub tape_age_ms: Option<i64>,
    /// Where that delay is being spent, when the provider can cut its own
    /// chain. `None` on a provider that cannot, and before the first sample.
    ///
    /// The cell shows the hop's name beside the figure and puts the numbers in
    /// the hover: a trader mid-session needs one word to know whether to look
    /// at their terminal or at this chart, and the breakdown only when they ask.
    pub feed_latency: Option<FeedLatency>,
    /// The deal recorder's cell — `REC 2 301 455 · 09:00:00 · file`, `REC
    /// off`, `RECORDED · day` — or none where the feed has no counter.
    pub deal_recording: Option<DealCell>,
    /// What the recorder has to say about the flow pane, beside that cell.
    pub deal_chip: Option<quantick_replay::recorder::DealChip>,
    /// Data-honesty label such as `side: inferred (tick rule)`, when the
    /// aggressor side is not venue truth.
    ///
    /// Short enough to sit beside the machinery readouts without pushing into
    /// them — the full story goes in [`StatusModel::side_detail`].
    pub side_note: Option<String>,
    /// The hover text behind [`StatusModel::side_note`], where the disclosure
    /// can be as long as it needs to be. `None` reuses the label itself.
    pub side_detail: Option<String>,
    /// The paper-trading cell: `SIM ±N pts` plus its sign for color, `None`
    /// while the simulator has never been touched (an idle chart owes no
    /// account line).
    pub sim_pnl: Option<(String, std::cmp::Ordering)>,
    /// The kill switch, for as long as it is on.
    pub kill: Option<quantick_paper::route::KillNotice>,
    /// Whether the price axis is auto-fitting.
    pub price_auto: bool,
    /// Rolling frames per second.
    pub fps: Option<f32>,
    /// Rolling mean frame time, in milliseconds.
    pub frame_avg_ms: Option<f32>,
    /// Rolling mean CPU cost per frame (update + tessellation + paint, no
    /// vsync wait), in milliseconds.
    pub frame_cpu_ms: Option<f32>,
    /// Whether the perf readings (fps, frame time, cpu) are shown
    /// (`window menu > Settings > Perf readings`).
    pub show_perf: bool,
    /// Why nothing is saved this session, when nothing is (decision DS7): a
    /// cell that stays on the line for as long as the session runs.
    pub saves_off: Option<String>,
}

/// The recording cell, with the state that colours it — red while the
/// counter is being written, amber while it is stale, quiet otherwise.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DealCell {
    pub text: String,
    pub tone: RecState,
}

impl DealCell {
    /// The cell for the recorder the chrome sees, or none where the view
    /// has no cell to show.
    #[must_use]
    pub fn of(view: Option<quantick_replay::recorder::RecordingView>) -> Option<Self> {
        let view = view?;
        Some(Self {
            text: view.status_cell()?,
            tone: view.state,
        })
    }
}

pub use quantick_feed::timing::{ReplayFigures, tape_text};

pub fn tape_tooltip(arrival_ms: Option<i64>, latency: Option<FeedLatency>) -> String {
    quantick_feed::timing::tape_tooltip(arrival_ms, latency, orderflow::format_window_ms)
}

/// What a click on the bar asked of the app this frame.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct StatusResponse {
    /// The SIM cell was clicked: open the Trading dock tab, where the
    /// position it summarizes is managed.
    pub open_trading_tab: bool,
    /// The clock was clicked: Settings opens on Display.
    pub open_display_settings: bool,
    /// The word was clicked: it opens and closes the recovery popup.
    pub word_clicked: bool,
    /// Where the word, while it is a door, and the tape cell's Reconnect were painted.
    pub drawn: quantick_ui_model::feed_notice::Drawn<egui::Rect>,
    /// The one-click control beside the word was pressed.
    pub reconnect: bool,
    /// The Reconnect beside the tape cell, while entries pause, was pressed.
    pub gate_reconnect: bool,
}

/// What the feed-state cell shows this frame.
#[derive(Debug, Clone, Default)]
pub struct StatusLead<'a> {
    pub word: Option<StatusWord>,
    /// The word opens the recovery popup: there is a report to read.
    pub door: bool,
    /// The popup it opens is up.
    pub open: bool,
    /// The reason, on the word's hover, so reading it takes no click.
    pub report: Option<crate::feed_notice::Report<'a>>,
    /// What the one-click control beside the word asks: the popup's first.
    pub action: NoticeAction,
    /// Why the tab shows another contract than it was opened on.
    pub note: Option<String>,
    /// Why entries pause, while the pause offers Reconnect beside the tape cell.
    pub gate: Option<&'a quantick_sources::sync::Desync>,
}

impl<'a> StatusLead<'a> {
    /// What the feed-state cell shows for this tab, and the reason behind the word.
    #[must_use]
    pub fn of(
        tab: &'a crate::shell::Tab,
        stall: Option<&'a quantick_sources::recovery::Stall>,
        now_ms: i64,
        open: bool,
    ) -> Self {
        Self {
            word: tab.core.connection.status_word(now_ms),
            door: tab.core.connection.has_recovery_door(),
            open,
            report: crate::feed_notice::report(&tab.link.notice, stall)
                .filter(crate::feed_notice::Report::is_offline)
                .map(|report| report.with_roll(tab.link.roll_note())),
            action: tab.link.quick_action(),
            note: tab
                .link
                .rolled
                .as_ref()
                .map(quantick_session::feed_state::Rolled::sentence),
            gate: (tab.paper.trade_gate()).filter(|gate| gate.offers_reconnect()),
        }
    }
}

/// Draw the status bar as the window's bottom panel. The clock clicks through
/// to Settings, and the SIM cell to the Trading tab.
pub fn draw(
    ui: &mut egui::Ui,
    model: &StatusModel,
    tz: TzOffset,
    lead: &StatusLead<'_>,
) -> StatusResponse {
    let ctx = &ui.ctx().clone();
    let palette = theme::get(ctx);
    let mut response = StatusResponse::default();
    // PanelState lives in the shared Context, not in its native viewport.
    egui::Panel::bottom(egui::Id::unique((ctx.viewport_id(), "status_bar")))
        .min_size(STATUS_BAR_HEIGHT)
        .frame(crate::panel_chrome::line_inside(
            egui::Frame::NONE
                .fill(palette.chrome())
                .inner_margin(egui::Margin::symmetric(10, 4)),
            |m| m.top = -1,
        ))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                // Wrap whole facts as cells, keeping their words together.
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                ui.spacing_mut().item_spacing.x = CELL_SPACING_PX;
                draw_lead(ui, lead, &mut response);
                draw_provenance(ui, model);
                if let Some(gate) = lead.gate.filter(|_| !lead.open) {
                    let why = |ui: &mut egui::Ui| _ = ui.label(gate.sentence());
                    let pressed = quick_control(ui, &NoticeAction::Reconnect, why);
                    response.gate_reconnect = pressed.clicked();
                    response.drawn.reconnect = Some(pressed.rect);
                }
                ui.separator();
                response.open_trading_tab = draw_content(ui, model);
                response.open_display_settings = draw_machinery(ui, model, tz);
                draw_kill(ui, model);
            });
        });
    response
}

/// The word: a grey dot and what is true of the feed. Only an attempt pulses.
fn draw_lead(ui: &mut egui::Ui, lead: &StatusLead<'_>, response: &mut StatusResponse) {
    let palette = theme::get(ui.ctx());
    if let Some(note) = &lead.note {
        ui.label(
            egui::RichText::new(note)
                .small()
                .color(palette.loading_meta()),
        );
    }
    let Some(word) = &lead.word else {
        return;
    };
    let dot = match word.word {
        "offline" | "no data" | "quiet" => Token::LoadingFaint.into(),
        _ if word.pulses => Ink::Token(Token::LoadingMeta, crate::loading::pulse(ui.ctx())),
        _ => Token::LoadingMeta.into(),
    };
    let text = match &word.age {
        Some(age) => format!("{} · {age}", word.word),
        None => word.word.to_owned(),
    };
    let sense = if lead.door {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let mut scene = chrome_scene::Lead {
        word: &text,
        dot,
        plate: false,
    };
    let size = chrome_scene::lead_size(&scene, &FontMeasure(ui.ctx(), &palette));
    let (rect, cell) = ui.allocate_exact_size(size.into(), sense);
    scene.plate = lead.door && (lead.open || cell.hovered());
    let prims = chrome_scene::lead(scene_painter::bounds(rect), &scene);
    scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &prims, &palette);
    if lead.door {
        response.drawn.chip = Some(rect);
        let cell = cell
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_ui(|ui| {
                if let Some(report) = &lead.report {
                    ui.label(report.headline);
                    if let Some(step) = report.next_step_text() {
                        ui.label(egui::RichText::new(step).color(palette.text_muted()));
                    }
                }
            });
        response.word_clicked = cell.clicked();
    }
    if word.reconnect && !lead.open {
        let cost = |ui: &mut egui::Ui| _ = ui.label(lead.action.cost());
        response.reconnect = quick_control(ui, &lead.action, cost).clicked();
    }
}

/// The one-click act a feed in trouble offers, `hover` saying why.
fn quick_control(
    ui: &mut egui::Ui,
    action: &NoticeAction,
    hover: impl FnOnce(&mut egui::Ui),
) -> egui::Response {
    let colour = theme::get(ui.ctx()).loading_meta();
    let text = egui::RichText::new(action.label()).small().color(colour);
    ui.add(egui::Label::new(text).sense(egui::Sense::click()))
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_ui(hover)
}

/// Venue, symbol, lag.
fn draw_provenance(ui: &mut egui::Ui, model: &StatusModel) {
    let palette = theme::get(ui.ctx());
    ui.label(egui::RichText::new(&model.venue).color(palette.text_muted()));
    ui.label(
        egui::RichText::new(&model.symbol)
            .monospace()
            .color(palette.text_primary()),
    );
    // The two measurements this cell can show are easy to conflate, so the
    // cell explains itself (audit: every readout answers on hover).
    ui.label(
        egui::RichText::new(tape_text(
            model.replay,
            model.feed_arrival_ms,
            model.tape_age_ms,
            model.feed_latency,
        ))
        .monospace()
        .color(palette.text_muted()),
    )
    // `on_hover_ui`, not `on_hover_text`: the split's sentences are built with
    // `format!`, and `on_hover_text` evaluates its argument on every frame
    // whether or not anyone is pointing at the cell. A per-frame allocation for
    // a tooltip nobody is reading is exactly the trade this repo does not make.
    .on_hover_ui(|ui| {
        ui.label(tape_tooltip(model.feed_arrival_ms, model.feed_latency));
    });
}

/// Middle section: honesty labels, the paper account and the axis hint.
/// Returns whether the SIM cell was clicked.
fn draw_content(ui: &mut egui::Ui, model: &StatusModel) -> bool {
    let palette = theme::get(ui.ctx());
    let mut sim_clicked = false;
    if let Some(reason) = &model.saves_off {
        ui.label(
            egui::RichText::new(SAVES_OFF_LABEL)
                .monospace()
                .color(palette.amber()),
        )
        .on_hover_text(reason);
    }
    if let Some(cell) = &model.deal_recording {
        let color = match cell.tone {
            RecState::Recording => palette.rec(),
            RecState::Stale => palette.amber(),
            RecState::Off | RecState::Recorded | RecState::Unsupported => palette.text_muted(),
        };
        ui.label(egui::RichText::new(&cell.text).monospace().color(color))
            .on_hover_text("the venue's deal counter: counted live and written to disk");
    }
    if let Some(chip) = &model.deal_chip {
        let color = match chip.tone {
            RecState::Recording => palette.rec(),
            RecState::Stale => palette.amber(),
            RecState::Off | RecState::Recorded | RecState::Unsupported => palette.text_muted(),
        };
        ui.label(egui::RichText::new(&chip.text).small().color(color))
            .on_hover_text(&chip.hover);
    }
    if let Some(note) = &model.side_note {
        // Inferred data wears the amber thread, like every not-quite-venue
        // truth on this chart. Kept short on purpose: this section shares its
        // row with the machinery readouts, and a long label overruns them.
        ui.label(egui::RichText::new(note).small().color(palette.amber()))
            .on_hover_text(model.side_detail.as_deref().unwrap_or(note.as_str()));
    }
    if let Some((text, sign)) = &model.sim_pnl {
        let color = crate::paper_chrome::points_color(&palette, (*sign as i8).into());
        // A click-through, not just a readout: the cell summarizes a
        // position managed two levels away, so it carries the way there.
        let cell = ui
            .add(
                egui::Label::new(egui::RichText::new(text).monospace().color(color))
                    .sense(egui::Sense::click()),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(
                "paper-trading, in points - simulated fills, not a broker \
                 account; click to open the Trading tab",
            );
        sim_clicked = cell.clicked();
    }
    if !model.price_auto {
        ui.label(
            egui::RichText::new("price: manual · double-click the axis to auto-fit")
                .small()
                .color(palette.text_faint()),
        );
    }
    sim_clicked
}

/// The kill switch, last on the line. It never adds a row, which would shorten
/// the chart: without room its short words cover the end of the readouts.
fn draw_kill(ui: &mut egui::Ui, model: &StatusModel) {
    let Some(kill) = &model.kill else { return };
    let palette = theme::get(ui.ctx());
    let [r, g, b] = rgb(Tone::Near, palette.resolved.dark).unwrap_or_default();
    let color = egui::Color32::from_rgb(r, g, b);
    let words = |ui: &egui::Ui, text: &str| {
        let text = egui::WidgetText::from(egui::RichText::new(text).strong().color(color));
        let extend = Some(egui::TextWrapMode::Extend);
        text.into_galley(ui, extend, f32::INFINITY, egui::TextStyle::Body)
    };
    // A cell wider than the window has stretched the row past its edge.
    let edge = ui.clip_rect().right() - CELL_SPACING_PX;
    let edge = edge.min(ui.max_rect().right());
    let room = edge - ui.cursor().left();
    let (long, short) = (words(ui, &kill.status), words(ui, kill.state.short()));
    let cell = if long.size().x <= room {
        ui.label(long)
    } else if short.size().x <= room {
        ui.label(short)
    } else {
        let size = egui::vec2(
            short.size().x + CELL_SPACING_PX,
            ui.spacing().interact_size.y,
        );
        let corner = egui::pos2(edge - size.x, ui.cursor().top());
        let over = egui::Rect::from_min_size(corner, size);
        ui.painter().rect_filled(over, 0.0, palette.chrome());
        ui.put(over, egui::Label::new(short))
    };
    cell.on_hover_text(&kill.sentence);
}

/// Whether slow frames are worth a warning: the first ones are slow while the
/// chart loads, so none before the market has said anything.
fn warns_slow(model: &StatusModel) -> bool {
    let running = model.replay.is_some() || model.feed_arrival_ms.is_some();
    running && (model.frame_avg_ms).is_some_and(|avg| avg > metrics::SLOW_FRAME_MS)
}

/// Machinery cells share the same wrapping flow as the provenance and content.
fn draw_machinery(ui: &mut egui::Ui, model: &StatusModel, tz: TzOffset) -> bool {
    let palette = theme::get(ui.ctx());
    let clock =
        egui::RichText::new(format!("{} {}", tz.label(), icons::CLOCK)).color(palette.text_muted());
    let clicked = ui
        .add(egui::Button::new(clock).frame(false))
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("Timezone and display settings")
        .clicked();
    if !model.show_perf {
        return clicked;
    }
    ui.separator();
    let slow = warns_slow(model);
    let fps_color = if slow {
        palette.warn()
    } else {
        palette.text_muted()
    };
    // The cpu cost rides along because frame time alone hides behind vsync:
    // a real incident needed exactly this split to tell "we are slow" from
    // "we are waiting for the display".
    ui.label(
        egui::RichText::new(perf_readout(
            model.fps,
            model.frame_avg_ms,
            model.frame_cpu_ms,
        ))
        .monospace()
        .color(fps_color),
    );
    clicked
}

#[cfg(test)]
#[path = "statusbar/tests/native_layout_tests.rs"]
mod native_layout_tests;

#[cfg(test)]
mod tests;
