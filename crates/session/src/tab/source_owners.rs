//! The tab as a source command's owners: the window effects
//! [`crate::tab_core::source`] decides, carried out on the feed
//! link, the panes, the paper account and the book.

use std::borrow::Borrow as _;

use crate::Act;
use crate::pane_stack::TabPane;
use crate::tab_core::source::{
    self, RecordingNote, SourceCommand, SourceFacts, SourceOutcome, SourceOwners, SourceParts,
    SourceRefusal,
};
use crate::tab_shell::{LiveSpawn, TabShell};
use quantick_drawings::DrawingId;
use quantick_sources::link_port::LinkPort;
use quantick_sources::link_request::LinkRequest;
use quantick_sources::seams::ResumeSeam;

use super::Tab;
use quantick_chart::loading::LoadingTask;
use quantick_stores::config::{AppConfig, ProviderKind};

/// Carry out `command` on `tab`, spawning a live feed through `spawn`.
pub(super) fn execute<S: TabShell>(
    tab: &mut Tab<S>,
    config: &AppConfig,
    command: SourceCommand<S::Recording>,
    spawn: &mut LiveSpawn<'_, S::Handle>,
) -> SourceOutcome {
    let leave_block = tab.paper.account().borrow().leave_block();
    let facts = SourceFacts {
        recording_attached: tab.link.replay.is_some(),
        transport: tab.capabilities(config).transport,
        latest_trade_ms: tab.link.latest_trade_ms,
        broker_holds: leave_block.is_some(),
    };
    let mut owners = TabSource { tab, config, spawn };
    let outcome = source::execute(command, config, facts, &mut owners);
    if outcome == SourceOutcome::Refused(SourceRefusal::BrokerHolds)
        && let Some(why) = leave_block
    {
        tab.paper.show_toast(why);
    }
    outcome
}

/// The tab, its config and the live spawn one command uses.
struct TabSource<'a, 's, S: TabShell> {
    tab: &'a mut Tab<S>,
    config: &'a AppConfig,
    spawn: &'a mut LiveSpawn<'s, S::Handle>,
}

impl<S: TabShell> SourceOwners for TabSource<'_, '_, S> {
    type Drawing = DrawingId;
    type Recording = S::Recording;
    fn parts(&mut self) -> SourceParts<'_, Self::Drawing> {
        let Tab { core, link, .. } = &mut *self.tab;
        SourceParts {
            core,
            seams: &mut link.seams,
            auto_roll: &mut link.auto_roll,
        }
    }
    fn describe(&self, recording: &S::Recording) -> RecordingNote {
        S::describe(recording)
    }
    fn spawn_live(&mut self, provider: ProviderKind, keep_timeline: bool) {
        let (symbol, mt, shelf) = (&self.tab.core.symbol, &self.config.metatrader, S::shelf());
        let handle = match (provider, self.config.plugin_id_of(&self.tab.core.feed_id)) {
            (ProviderKind::Plugin, Some(id)) => S::spawn_plugin(id, symbol),
            _ => (self.spawn)(provider, symbol, mt, shelf),
        };
        // Dropping the old handle stops the old feed thread.
        self.tab.attach_with(handle, keep_timeline);
    }
    fn spawn_recording(&mut self, recording: S::Recording) -> Option<String> {
        let handle = S::spawn_recording(recording, &self.config.metatrader);
        self.tab.attach_with(handle, false);
        (self.tab.link.replay.as_ref()).map(|link| link.symbol().to_owned())
    }
    fn detach_recording(&mut self) {
        self.tab.link.replay = None;
        S::detach_recording(&mut self.tab.port);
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
        let pane = &self.tab.flow_pane;
        if let Some(mut seam) = ResumeSeam::of_tape(pane.series.state.trades()) {
            // Each page is older than the one before it.
            if let Some(oldest) = pane.unpublished_history().last().and_then(|p| p.first()) {
                seam = seam.reaching_back_to(oldest);
            }
            let _ = self.tab.port.request(LinkRequest::ResumeAfter(seam));
        }
    }
}
