//! Origin and recorded-author types for in-process control-plane actions.
//!
//! Contract: every in-process action call tags its origin with [`ActionOrigin`]
//! so the gateway and trace sidecar distinguish human gestures, trace replays,
//! launch hooks, and authorized remote clients.
//! Owner: `quantick-control-wire`.

use quantick_control::envelope::{ActorContext, ActorKind};

/// Where an action came from: the human at this window, whose action during a
/// replay is recorded in the control trace; the control trace itself replaying
/// that action, which must not be recorded again; or an authorized client on
/// the local gateway, carrying the actor the *connection* proved — never one
/// the payload claimed.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ActionOrigin {
    Human,
    /// The trace speaking, carrying the operator the recorded run attributed
    /// the action to. Automation is what *acts* now — that is what a mark
    /// reports as its target source — but what the action produces belongs to
    /// whoever produced it the first time, or to nobody when that was the
    /// trader's own hand. A rerun that stamped every object "automation"
    /// would not be the session it claims to reproduce.
    TraceReplay(Box<RecordedActor>),
    Remote(Box<ActorContext>),
    /// A launch hook acting as an agent, which no replay's trace records.
    LaunchHook(Box<ActorContext>),
}

/// Who a recorded action belonged to, as its trace line says.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RecordedActor {
    pub actor_kind: ActorKind,
    pub client_name: String,
}

impl ActionOrigin {
    #[must_use]
    pub fn actor_kind(&self) -> ActorKind {
        match self {
            Self::Human => ActorKind::HumanUi,
            Self::TraceReplay(_) => ActorKind::Automation,
            Self::Remote(actor) | Self::LaunchHook(actor) => actor.actor_kind,
        }
    }

    #[must_use]
    pub fn is_trace_replay(&self) -> bool {
        matches!(self, Self::TraceReplay(_))
    }
}
