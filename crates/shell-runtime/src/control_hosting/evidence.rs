//! An evidence bundle's ingredients, collected on the application thread.
//! What a bundle is, carries and refuses is `quantick_control_wire::evidence`'s;
//! this is the one read of it that needs the window, the clock and entropy.

use std::collections::BTreeSet;

use quantick_control::{
    error::ControlError,
    id::{EvidenceId, PermissionId, ResourceId},
};
use quantick_control_handlers::standard::StandardHost;
use quantick_control_wire::evidence::{
    EvidenceCapture, EvidenceCaptureInput, recent_events, redact_configuration, screenshot_gap,
};
use quantick_gateway::runtime_id_bytes;

use super::contract::UiReadContext;
use crate::metrics;

/// Collect one bundle's ingredients on the application thread.
///
/// The module's own assembly, called by the registered capability the way
/// `chart_window_prevalidated` is: the dispatch layer decides *whether* a
/// read may run, and this decides *what* it reads, so neither has to know
/// the other's business. Everything expensive is left to
/// [`EvidenceCapture::into_manifest`], which runs off this thread.
///
/// `source_scopes` arrives already checked against the connection's grant —
/// the capability's prepare step computed it, and the dispatcher refused the
/// request if it exceeded the grant. It is carried into the bundle so every
/// later chunk read can recheck it against a grant that may since have
/// changed.
pub fn capture_prevalidated<H: StandardHost + ?Sized + 'static>(
    context: &mut UiReadContext<'_, H>,
    input: &EvidenceCaptureInput,
    source_scopes: BTreeSet<PermissionId>,
) -> Result<EvidenceCapture, ControlError> {
    let mut snapshot =
        context
            .projections
            .capture(context.app, context.instance_id, &input.scopes)?;
    snapshot.window_id = context.window_id;
    let events = recent_events(context.journal, context.instance_id, input.event_limit)?;
    let (configuration, mut pending_gaps) = redact_configuration(context.app.config());
    let screenshot = if input.screenshot {
        let taken = context.screenshot.take();
        if taken.is_none() {
            pending_gaps.push(screenshot_gap("frame_not_delivered"));
        }
        taken
    } else {
        pending_gaps.push(screenshot_gap("not_requested"));
        None
    };
    Ok(EvidenceCapture {
        evidence_id: EvidenceId::from_bytes(runtime_id_bytes()?),
        resource_id: ResourceId::from_bytes(runtime_id_bytes()?),
        instance_id: context.instance_id.clone(),
        session: context.session.clone(),
        snapshot,
        events,
        system: quantick_control_host::system::snapshot(context.build),
        configuration,
        screenshot,
        pending_gaps,
        source_scopes,
        store: context.evidence.clone(),
        store_epoch: context.evidence.epoch(),
        captured_at_unix_ms: metrics::wall_clock_ms(),
    })
}
