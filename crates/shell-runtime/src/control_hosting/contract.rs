//! The application-thread read port: what one dispatched read may touch, and
//! the reads it makes over the window lent as the host.

use std::collections::BTreeSet;

use quantick_control::{
    error::ControlError,
    id::{InstanceId, PermissionId, SnapshotScopeId},
    system::BuildIdentity,
    wire::WireU64,
};
use quantick_control_handlers::{observer::UiReadPort, standard::StandardHost};
use quantick_control_host::{
    events::{EventsReadInput, read_page},
    evidence::EvidenceStore,
    journal::{EventJournal, EventPage},
    projection::{ProjectionRegistry, SnapshotCapture},
};
use quantick_control_wire::{
    chart::{ChartWindowInput, ChartWindowPage},
    evidence::{EvidenceCapture, EvidenceCaptureInput, RawScreenshot, SessionIdentity},
};

use crate::metrics;

/// Everything one application-thread read may touch.
///
/// A struct rather than a parameter list because the set grows with the tier:
/// evidence needs the retained store, the connection's grant and the frame's
/// pixels on top of what a snapshot needs, and threading four more arguments
/// through every implementation would make each of them harder to read for the
/// benefit of one.
pub struct UiReadContext<'a, H: ?Sized> {
    pub projections: &'a mut ProjectionRegistry<H>,
    pub journal: &'a EventJournal,
    pub app: &'a H,
    pub instance_id: &'a InstanceId,
    pub session: &'a SessionIdentity,
    pub evidence: &'a EvidenceStore,
    /// The pixels of the frame just painted, when one was asked for and has
    /// arrived. Taken by the read that uses it, so a stale image can never be
    /// served to the next capture.
    pub screenshot: &'a mut Option<RawScreenshot>,
    pub window_id: Option<WireU64>,
    /// The build a bundle says it was taken on.
    pub build: BuildIdentity,
}

impl<H: StandardHost + ?Sized + 'static> UiReadPort for UiReadContext<'_, H> {
    fn snapshot(&mut self, scopes: &[SnapshotScopeId]) -> Result<SnapshotCapture, ControlError> {
        self.projections.capture(self.app, self.instance_id, scopes)
    }
    fn window_id(&self) -> Option<WireU64> {
        self.window_id
    }
    fn chart(
        &self,
        input: &ChartWindowInput,
        canonical_query: &serde_json::Value,
    ) -> Result<ChartWindowPage, ControlError> {
        quantick_control_handlers::chart::chart_window_prevalidated(
            self.app,
            self.instance_id,
            &input.query,
            canonical_query,
            input.cursor.as_ref(),
            metrics::wall_clock_ms(),
        )
    }
    fn events(&self, input: &EventsReadInput, timed_out: bool) -> Result<EventPage, ControlError> {
        read_page(
            self.journal,
            self.instance_id,
            input.cursor.as_ref(),
            input.start,
            input.limit,
            timed_out,
        )
    }
    fn evidence(
        &mut self,
        input: &EvidenceCaptureInput,
        source_scopes: BTreeSet<PermissionId>,
    ) -> Result<EvidenceCapture, ControlError> {
        super::evidence::capture_prevalidated(self, input, source_scopes)
    }
}
