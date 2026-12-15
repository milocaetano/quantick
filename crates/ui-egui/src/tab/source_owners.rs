//! The tab as a source command's owners: the window effects
//! [`quantick_session::tab_core::source`] decides, carried out on the feed
//! link, the panes, the paper account and the book.

use quantick_session::Act;
use quantick_session::link::LinkPort;
use quantick_session::link::{LinkRequest, ResumeSeam};
use quantick_session::pane_stack::TabPane;
use quantick_session::tab_core::source::{
    self, RecordingNote, SourceCommand, SourceFacts, SourceOutcome, SourceOwners, SourceParts,
};

use super::Tab;
use crate::config::{AppConfig, ProviderKind};
use crate::loading::LoadingTask;
use crate::paper_home::shelf_dir;
use crate::tab_link::{self, LiveFeedSpawn, ReplayRequest};

/// Carry out `command` on `tab`, spawning a live feed through `spawn`.
pub(super) fn execute(
    tab: &mut Tab,
    config: &AppConfig,
    command: SourceCommand<ReplayRequest>,
    spawn: &mut LiveFeedSpawn<'_>,
) -> SourceOutcome {
    let facts = SourceFacts {
        recording_attached: tab.link.replay.is_some(),
        transport: tab.capabilities(config).transport,
        latest_trade_ms: tab.link.latest_trade_ms,
    };
    let mut owners = TabSource { tab, config, spawn };
    source::execute(command, config, facts, &mut owners)
}

/// The tab, its config and the live spawn one command uses.
struct TabSource<'a, 's> {
    tab: &'a mut Tab,
    config: &'a AppConfig,
    spawn: &'a mut LiveFeedSpawn<'s>,
}

impl SourceOwners for TabSource<'_, '_> {
    type Drawing = crate::drawings::DrawingId;
    type Recording = ReplayRequest;
    fn parts(&mut self) -> SourceParts<'_, Self::Drawing> {
        let Tab { core, link, .. } = &mut *self.tab;
        SourceParts {
            core,
            seams: &mut link.seams,
            auto_roll: &mut link.auto_roll,
        }
    }
    fn describe(&self, recording: &ReplayRequest) -> RecordingNote {
        RecordingNote {
            label: recording.session.label(),
            file: recording.session.path.display().to_string(),
            trades: recording.session.trades.len(),
            speed: recording.options.speed,
        }
    }
    fn spawn_live(&mut self, provider: ProviderKind, keep_timeline: bool) {
        let (symbol, mt, shelf) = (&self.tab.core.symbol, &self.config.metatrader, shelf_dir());
        let handle = match (provider, self.config.plugin_id_of(&self.tab.core.feed_id)) {
            (ProviderKind::Plugin, Some(id)) => tab_link::spawn_plugin(id, symbol),
            _ => (self.spawn)(provider, symbol, mt, shelf),
        };
        // Dropping the old handle stops the old feed thread.
        self.tab.attach_with(handle, keep_timeline);
    }
    fn spawn_recording(&mut self, recording: ReplayRequest) -> Option<String> {
        let handle = tab_link::spawn_recording(recording, &self.config.metatrader);
        self.tab.attach_with(handle, false);
        (self.tab.link.replay.as_ref()).map(|link| link.symbol().to_owned())
    }
    fn detach_recording(&mut self) {
        self.tab.link.replay = None;
        self.tab.port.detach_recording();
    }
    fn flatten_paper(&mut self) {
        self.tab.paper.on_timeline_reset();
    }
    fn candles_market_changed(&mut self) {
        for pane in self.tab.panes_mut() {
            pane.presentation.candles.market_changed();
        }
    }
    fn reset_panes(&mut self) {
        for pane in self.tab.panes_mut() {
            pane.reset_series();
        }
        self.tab.drop_overlay_gestures();
    }
    fn mark_drawings_market_changed(&mut self) {
        for pane in self.tab.panes_mut() {
            pane.drawings.mark_market_changed();
        }
    }
    fn await_opening_fill(&mut self) {
        // The old feed's unanswered loads died with its channel.
        self.tab.run_session(None, Act::OpeningFill(None));
        self.tab.loading.restart(LoadingTask::History);
        self.tab.link.latest_trade_latency_ms = None;
        let symbol = self.tab.core.symbol.clone();
        self.tab.tape_mut().reset_for_symbol(symbol);
    }
    fn reset_market_state(&mut self, keep_readings: bool) {
        self.tab.reset_market_state(keep_readings);
    }
    fn stash_readings(&mut self) {
        let readings = self.tab.flow_pane.series.state.deal_samples().to_vec();
        self.tab.core.deal_recorder.stash(readings);
    }
    fn restore_readings(&mut self, readings: &[quantick_engine::DealSample]) {
        self.tab.retain_deal_samples(readings);
    }
    fn apply_asset_bubbles(&mut self) {
        self.tab.apply_asset_bubbles_after_switch(self.config);
    }
    fn disable_book(&mut self) {
        let generation = self.tab.next_book_generation();
        self.tab.tape_mut().set_enabled(false, generation);
    }
    fn ensure_book_capture(&mut self) {
        self.tab.ensure_book_capture(self.config);
    }
    fn send_resume_seam(&mut self) {
        let tape = self.tab.flow_pane.series.state.trades();
        if let Some(seam) = ResumeSeam::of_tape(tape) {
            let _ = self.tab.port.request(LinkRequest::ResumeAfter(seam));
        }
    }
}
