//! The REC control's capability: start or stop recording a tab's deal
//! counter, from a script exactly as from the button.
//!
//! The reads live in [`super::feed`]'s `feed.status` scope, whose
//! `deal_recording` field is the same recorder view every chrome surface
//! draws. This module is the act. It sits in the `feed` module beside
//! `feed.reconnect`, under the same cockpit permission: recording writes a
//! file the trader asked for and nothing the chart holds is touched, so it
//! is neither destructive nor risky, and it can be undone by the same call.
//! The call, the view on the wire and every refusal are
//! [`quantick_control_handlers::deal_recording`]'s; here is the tab's
//! recorder as that call acts on it.

use quantick_control_handlers::deal_recorder::{DealRecorder, DealRefusal};
pub(crate) use quantick_control_handlers::deal_recording::snapshot;
use quantick_replay::recorder::RecordingView;

use crate::deal_recording::DealRecordingAction;
use crate::tab::Tab;

impl DealRecorder for Tab {
    fn replaying(&self) -> bool {
        self.link.replay.is_some()
    }
    fn recorded_symbol(&self) -> &str {
        &self.core.symbol
    }
    fn recorder_view(&self) -> Option<RecordingView> {
        self.deal_recording_view()
    }
    /// Through [`quantick_session::tab_core::deals::TabDeals::try_execute`]:
    /// the outcome carried out as the button's is.
    fn act_on_recorder(&mut self, action: DealRecordingAction) -> Result<(), DealRefusal> {
        let focused = self.focused_side().index();
        let caps = *self.link.feed_capabilities.borrow();
        let now = crate::metrics::wall_clock_ms();
        let outcome = self.deals().try_execute(action, now, focused, caps)?;
        Ok(self.carry_out_deal(outcome)?)
    }
}
