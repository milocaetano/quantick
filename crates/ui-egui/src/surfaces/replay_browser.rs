//! Registered global replay browser. Receivers and native mechanics stay here.
use super::{Adapter, HostEffect, SurfaceResponse, ViewContext};
use crate::replay_view::{
    MarketMenu, ReplayAction, TRANSPORT_HEIGHT, badge, seek_track, speed_chip, thousands,
};
use crate::theme;
use eframe::egui;
use egui_phosphor::regular as icons;
use quantick_feed::replay_desk::{GetDataAction, GetDataPanel, SessionLoader};
use quantick_feed::{ReplayOptions, ReplayRequest};
use quantick_platform::dialog::{self, DialogAnswer, DialogKind, DialogRequest, DialogSlot};
use quantick_replay::{clock::ReplayControl, clock::SPEEDS, library};
use quantick_session::feed_state::ReplayView;
use quantick_stores::config::AppConfig;
use quantick_ui_model::error::ModelError;
use quantick_ui_model::{
    UpdateSession,
    replay_browser::{Effects, Intent, LocalEffect, Model},
};
use std::{path::PathBuf, sync::Arc};
#[path = "replay_browser/page.rs"]
mod page;

pub(crate) type ReplayBrowser = Adapter<Model, View>;
pub(crate) struct ReplayIo {
    loader: SessionLoader,
    picker: DialogSlot,
    pub(crate) get_data: GetDataPanel,
}
impl Default for ReplayIo {
    fn default() -> Self {
        Self {
            loader: SessionLoader::default(),
            picker: DialogSlot::default(),
            get_data: GetDataPanel::new(quantick_shell_runtime::paper_home::shelf_dir().as_deref()),
        }
    }
}
#[derive(Default)]
pub(crate) struct View {
    pub(crate) io: ReplayIo,
    pub(crate) scrub: Option<f32>,
    pass_link: Option<ReplayView>,
    transport: Option<ReplayAction>,
    /// What the drawer page asked since the last pass.
    asked: Effects,
    /// Whether the page was drawn since the last pump.
    shown: bool,
    /// The chart on screen, and whether this pass is another window's.
    chart: u64,
    background: bool,
    /// The page took the chart's market, once.
    seeded: bool,
}
/// Every ordinary intent executes one local operation, then settles its terminal receipt.
pub(crate) fn dispatch(session: &mut UpdateSession<'_, Model>, io: &mut ReplayIo, intent: Intent) {
    session.with_local_effects(
        &mut |mut effects| {
            let receipt = effects.local.take().map(|operation| io.execute(operation));
            (effects, receipt)
        },
        |session| session.update(intent),
    );
}
impl ReplayIo {
    fn execute(&mut self, operation: LocalEffect) -> Intent {
        match operation {
            LocalEffect::Scan { folder } => {
                let root = PathBuf::from(folder.trim());
                let library = library::scan(&root);
                tracing::info!(target: "quantick::app", schema_version = 1_u8, event_code = "REPLAY_FOLDER_SCANNED", folder = %root.display(), sessions = library.sessions.len(), problems = library.problems.len(), "scanned a replay folder");
                self.get_data.folder_rescanned();
                Intent::ScanCompleted(library)
            }
            LocalEffect::PickFolder { folder } => {
                let request = DialogRequest {
                    thread: "quantick-replay-picker",
                    title: "Choose a replay folder",
                    kind: DialogKind::PickFolder,
                    filter: None,
                    start_dir: Some(PathBuf::from(folder.trim())),
                    file_name: None,
                };
                self.picker.hold((), dialog::open(request));
                Intent::PickerStarted
            }
            LocalEffect::Load { path, day_before } => {
                self.loader.start(path, day_before);
                Intent::LoadStarted
            }
            LocalEffect::LookUp { folder, symbol } => {
                self.get_data.choose(&symbol, None);
                self.get_data.probe(&folder);
                Intent::LookedUp
            }
        }
    }
    fn picker_event(&mut self) -> Option<Intent> {
        let folder = match self.picker.poll()?.1 {
            DialogAnswer::Cancelled | DialogAnswer::Lost => None,
            DialogAnswer::Chosen(path) => Some(path.display().to_string()),
        };
        Some(Intent::PickerCompleted(folder))
    }
}
impl View {
    fn pump(&mut self, session: &mut UpdateSession<'_, Model>, ctx: &egui::Context) {
        // A day that lands opens on the focused window's chart, never another.
        if self.background {
            return;
        }
        if !std::mem::take(&mut self.shown) {
            self.io.get_data.forget_play();
        }
        if let Some(event) = self.io.picker_event() {
            dispatch(session, &mut self.io, event);
        }
        let landed = self
            .io
            .get_data
            .pump(session.state().library.as_ref(), session.state().day_before);
        if self.io.get_data.is_busy() {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
        let play = match &landed {
            Some(GetDataAction::Downloaded(path)) if self.io.get_data.take_play() => {
                Some(path.clone())
            }
            _ => None,
        };
        let event = match landed {
            Some(GetDataAction::Downloaded(path)) => Some(Intent::Downloaded(path)),
            Some(GetDataAction::Fetched) => Some(Intent::DownloadRefreshed),
            None => None,
        };
        if let Some(event) = event {
            dispatch(session, &mut self.io, event);
        }
        if let Some(path) = play {
            dispatch(session, &mut self.io, Intent::Play(path));
        }
        if let Some(result) = self.io.loader.poll() {
            dispatch(
                session,
                &mut self.io,
                Intent::LoadCompleted(result.map_err(|error| ModelError::host(error.to_string()))),
            );
        }
    }
}
impl super::View<Model> for View {
    fn paint_updated(
        &mut self,
        session: &mut UpdateSession<'_, Model>,
        target: &mut ViewContext<'_>,
        _: Option<&super::SurfaceEnv<'_>>,
    ) {
        // One supplied link is consumed at entry, retaining its live playback atomics.
        let link = self.pass_link.take();
        self.transport = None;
        self.pump(session, target.context());
        if let Some(link) = link {
            let ui = target.ui.as_deref_mut();
            self.transport = ui.and_then(|ui| self.draw_transport(ui, &link));
        }
    }
}
pub(crate) fn effects(effects: Effects) -> SurfaceResponse {
    assert!(
        effects.local.is_none(),
        "replay local effects must settle before host conversion"
    );
    SurfaceResponse {
        model_effects: vec![HostEffect::ReplayBrowser(effects)],
    }
}
fn merge(asked: &mut Effects, response: SurfaceResponse) {
    for effect in response.model_effects {
        if let HostEffect::ReplayBrowser(effects) = effect {
            asked.merge(effects);
        }
    }
}
/// Consume the completed payload once, beside what the pass asked for.
/// Successful loading precedes transport input.
pub(crate) fn take_action(
    browser: &mut ReplayBrowser,
    response: SurfaceResponse,
) -> (Option<ReplayAction>, Effects) {
    let mut asked = std::mem::take(&mut browser.view.asked);
    merge(&mut asked, response);
    let action = asked.open_loaded.and_then(|(speed, autoplay)| {
        browser.view.io.loader.take().map(|session| {
            ReplayAction::Open(Box::new(ReplayRequest {
                session: Arc::new(session),
                options: ReplayOptions {
                    speed,
                    autoplay,
                    ..Default::default()
                },
            }))
        })
    });
    let transport = browser.view.transport.take();
    (action.or(transport), asked)
}
pub(crate) trait ReplayBrowserExt {
    fn initialize(&mut self, stored: Option<&str>, day_before: Option<bool>);
    #[cfg(test)]
    fn new_browser(stored: Option<&str>, day_before: Option<bool>) -> Self;
    fn dispatch(&mut self, intent: Intent) -> Effects;
    #[cfg(test)]
    fn open_browser(&mut self);
    fn page(&mut self, ui: &mut egui::Ui);
    fn day_before(&self) -> bool;
    fn is_loading(&self) -> bool;
    fn markets<'a>(&mut self, config: &'a AppConfig, feed: &str) -> (Vec<&'a str>, Vec<&'a str>);
    fn bind_pass(&mut self, link: Option<&ReplayView>, market: &MarketMenu<'_>);
    #[cfg(test)]
    fn browser_is_open(&self) -> bool;
}
impl ReplayBrowserExt for ReplayBrowser {
    fn initialize(&mut self, stored: Option<&str>, day_before: Option<bool>) {
        self.dispatch(Intent::Initialize {
            // `QUANTICK_REPLAY_DIR`, read by the launch root.
            folder: quantick_shell_runtime::replay_home::resolve(
                quantick_shell_runtime::operator_home::operator_paths()
                    .replay_dir
                    .as_deref(),
                stored,
            ),
            stored: stored.map(str::to_owned),
            day_before,
        });
    }
    #[cfg(test)]
    fn new_browser(stored: Option<&str>, day_before: Option<bool>) -> Self {
        let mut browser = Self::new(View::default(), effects)
            .in_slots(&[quantick_ui_model::Slot::EarlyEdgePanels]);
        browser.initialize(stored, day_before);
        browser
    }
    fn dispatch(&mut self, intent: Intent) -> Effects {
        let mut result = Effects::default();
        self.with_updates(
            |response| merge(&mut result, response),
            |view, session| dispatch(session, &mut view.io, intent),
        );
        result
    }
    #[cfg(test)]
    fn open_browser(&mut self) {
        self.dispatch(Intent::OpenBrowser);
    }
    fn page(&mut self, ui: &mut egui::Ui) {
        let mut asked = Effects::default();
        self.with_updates(
            |response| merge(&mut asked, response),
            |view, session| {
                view.shown = true;
                BrowserPaint { session, view }.draw_page(ui);
            },
        );
        self.view.asked.merge(asked);
    }
    fn day_before(&self) -> bool {
        self.model_state.day_before
    }
    fn is_loading(&self) -> bool {
        self.model_state.loading.is_some()
    }
    /// The configured symbols some provider downloads, and the rest.
    fn markets<'a>(&mut self, config: &'a AppConfig, feed: &str) -> (Vec<&'a str>, Vec<&'a str>) {
        let desk = &mut self.view.io.get_data;
        let markets =
            (config.feeds.iter()).map(|one| (&*one.id, &*one.provider, one.symbols.as_slice()));
        desk.serve(feed, markets, &config.broker.plugins);
        (config.feeds.iter())
            .flat_map(|one| one.symbols.iter().map(String::as_str))
            .partition(|symbol| desk.offers(symbol))
    }
    fn bind_pass(&mut self, link: Option<&ReplayView>, market: &MarketMenu<'_>) {
        self.view.pass_link = link.cloned();
        self.view.background = market.chart.is_none();
        if let Some(chart) = market.chart
            && std::mem::replace(&mut self.view.chart, chart) != chart
        {
            self.view.io.get_data.forget_play();
        }
        self.model_state
            .observe_market(market.current, &market.catalogue, &market.unserved);
    }
    #[cfg(test)]
    fn browser_is_open(&self) -> bool {
        self.model_state.browser_open
    }
}
#[cfg(any(feature = "harness", test))]
pub(crate) struct LaunchReplay<'a>(pub &'a mut ReplayBrowser);
#[cfg(any(feature = "harness", test))]
impl quantick_ui_model::launch_scenario::Replay for LaunchReplay<'_> {
    fn state(&self) -> &quantick_ui_model::replay_browser::State {
        &self.0.model_state
    }
    fn dispatch(&mut self, intent: Intent) -> Effects {
        self.0.dispatch(intent)
    }
}
pub(crate) struct BrowserPaint<'a, 'b> {
    pub session: &'a mut UpdateSession<'b, Model>,
    pub view: &'a mut View,
}
impl BrowserPaint<'_, '_> {
    fn dispatch(&mut self, intent: Intent) {
        dispatch(self.session, &mut self.view.io, intent);
    }
}
impl View {
    /// The transport strip: one 30 px row directly above the status bar while
    /// a session is playing — part of the status system, not an island (§8).
    pub(crate) fn draw_transport(
        &mut self,
        ui: &mut egui::Ui,
        link: &ReplayView,
    ) -> Option<ReplayAction> {
        let ctx = &ui.ctx().clone();
        let palette = theme::get(ctx);
        let mut action = None;
        let status = &link.status;

        egui::Panel::bottom(egui::Id::unique((ctx.viewport_id(), "replay_transport")))
            .exact_size(TRANSPORT_HEIGHT)
            .frame(crate::panel_chrome::line_inside(
                egui::Frame::NONE
                    .fill(palette.chrome())
                    .inner_margin(egui::Margin::symmetric(10, 3)),
                |m| m.top = -1,
            ))
            .show(ui, |ui| {
                ui.visuals_mut().override_text_color = Some(palette.text_primary());
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if ui
                        .button(icons::SKIP_BACK)
                        .on_hover_text("Back to the first print")
                        .clicked()
                    {
                        action = Some(ReplayAction::Control(ReplayControl::Restart));
                    }
                    // The button states what it does, rather than toggling
                    // blind: it reads the same status it draws, so a click
                    // cannot invert a state that changed between frames.
                    let playing = status.playing && !status.finished;
                    let (label, hint, control) = if playing {
                        (icons::PAUSE, "Pause (Space)", ReplayControl::Pause)
                    } else {
                        (icons::PLAY, "Play (Space)", ReplayControl::Play)
                    };
                    if ui
                        .button(egui::RichText::new(label).color(palette.amber()))
                        .on_hover_text(hint)
                        .clicked()
                    {
                        action = Some(ReplayAction::Control(control));
                    }

                    badge(ui, "REPLAY");
                    ui.label(egui::RichText::new(link.label()).color(palette.text_primary()));
                    // Two days on one chart is never left to be inferred from
                    // the bars: the recording says which day was joined in
                    // front of it, or why none was when one was there to join.
                    if let Some(joined) = link.session.day_before_label() {
                        ui.label(egui::RichText::new(format!("+ {joined}")).color(palette.text_muted()).small())
                            .on_hover_text(
                                "The day before, joined in front of this session: its order flow is already on the chart, and play starts on the day you picked",
                            );
                    } else if let Some(problem) = link.session.day_before_problem.as_ref() {
                        ui.label(egui::RichText::new("no day before").color(palette.warn()).small())
                            .on_hover_text(format!("{}\n{}", problem.detail, problem.advice));
                    }
                    ui.label(
                        egui::RichText::new(link.clock_text(self.scrub))
                            .monospace()
                            .color(palette.amber()),
                    );

                    for speed in SPEEDS {
                        let selected = (status.speed - speed).abs() < f32::EPSILON;
                        if speed_chip(ui, speed, selected).clicked() {
                            action = Some(ReplayAction::Control(ReplayControl::SetSpeed(speed)));
                        }
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .button(icons::X)
                            .on_hover_text("Close the replay and go back to the live feed")
                            .clicked()
                        {
                            action = Some(ReplayAction::Close);
                        }
                        action = self.draw_seek(ui, ctx, link).or(action.take());
                    });
                });
            });

        // Space toggles playback, the way every media transport behaves. Only
        // while nothing has keyboard focus, so typing in a field is untouched.
        if ctx.memory(|m| m.focused().is_none()) && ctx.input(|i| i.key_pressed(egui::Key::Space)) {
            action = Some(ReplayAction::Control(ReplayControl::TogglePlay));
        }
        action
    }

    fn draw_seek(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        link: &ReplayView,
    ) -> Option<ReplayAction> {
        let (palette, status, mut action) = (theme::get(ctx), &link.status, None);
        // Counted over the session being rehearsed, like the
        // seek track beside it: a joined day is context the
        // chart was handed, and counting its prints here would
        // open a fresh replay at "half played". Asked of the
        // link rather than worked out here, so the control
        // plane cannot answer the same question differently.
        let (played, total) = link.day_prints();
        ui.label(
            egui::RichText::new(format!(
                "{} / {} prints",
                thousands(played),
                thousands(total)
            ))
            .color(palette.text_muted())
            .small(),
        );
        // The seek track takes every pixel left between the
        // speed chips and the counts.
        if let Some(fraction) = seek_track(ui, status.progress(), &mut self.scrub) {
            action = Some(ReplayAction::Control(ReplayControl::SeekToFraction(
                fraction,
            )));
        }
        if self.scrub.is_some() {
            let (layer, id) = (ui.layer_id(), ui.scope_id().with("scrub_time"));
            let time = link.clock_text(self.scrub);
            let anchor = egui::PopupAnchor::Pointer;
            egui::Tooltip::always_open(ctx.clone(), layer, id, anchor)
                .show(|ui| ui.monospace(time));
        }
        action
    }
}

/// The page in a window of its own, for tests that draw it without the dock.
#[cfg(test)]
pub(crate) fn page_window(browser: &mut ReplayBrowser, ctx: &egui::Context) {
    if browser.model_state.browser_open {
        egui::Window::new("Replay page")
            .collapsible(false)
            .default_size(crate::popup::window_size(ctx, egui::vec2(560.0, 460.0)))
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ctx, |ui| browser.page(ui));
    }
}

#[cfg(test)]
#[path = "replay_browser/tests.rs"]
mod tests;
