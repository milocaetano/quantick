//! Deterministic indicator sessions over the existing host and script engine.
//! The caller owns admission, transport, clocks and persistence. Effects run
//! synchronously at the original transitions, without buffering output history.
mod batch;
mod flow_join;
mod lane;
mod lane_transport;
mod protocol;
mod publication;
mod session;
mod source;
mod worker;
pub use batch::{Applying, Publishing};
pub use flow_join::{BookJoin, FlowJoin};
pub use lane::{LaneDiagnostics, MAX_LANE_RUNGS};
pub use lane_transport::LaneTransport;
pub use protocol::{
    IndicatorCommand, IndicatorEvent, LaneSample, SlotId, fold_parked, unloaded_script_events,
};
pub use session::IndicatorSession;
pub use source::IndicatorSource;
#[cfg(any(test, feature = "test-support"))]
pub use worker::LaneProbe;
pub use worker::{IndicatorWorker, ScriptTitle, WorkerCommand};

use quantick_indicators::script_runtime::ScriptRuntime;

/// Positional rebinding facts, reported before constructing the new script.
#[derive(Debug)]
pub struct InputsRebound<'a> {
    pub script: &'a str,
    pub saved: usize,
    pub declared: usize,
    pub kept: usize,
    pub count_changed: bool,
}
/// Synchronous outputs, without a session, clock or host-control capability.
/// Blocking or unwinding stops the transition at that emission. The recipient
/// owns delivery-failure policy; the domain does not cancel on disconnection.
pub trait SessionEffects {
    fn event(&mut self, event: IndicatorEvent);
    fn inputs_rebound(&mut self, diagnostic: InputsRebound<'_>);
    /// The engine JavaScript indicators run on, which the shell lends; `None`
    /// where it lends none, and a `.js` indicator is then an error slot.
    fn javascript(&self) -> Option<&'static dyn ScriptRuntime> {
        None
    }
}
