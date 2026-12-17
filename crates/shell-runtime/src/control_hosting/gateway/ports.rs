//! The access's answers to `quantick_control_handlers`' access traits: the
//! journal every action records through, and getting the trader's attention,
//! the per-connection budget and the journal the notify handlers in
//! `quantick_control_handlers::notify` run through. The budget is
//! `quantick_control_host::rate::TokenBucket`; the handlers are told only
//! whether a call fits and how long until one would.
//!
//! Rate class: a human or an agent asking for attention. Never per trade,
//! never per frame.

use std::time::Duration;

use quantick_control::envelope::{ActorContext, ActorKind};
use quantick_control::wire::WireU64;
use quantick_control_handlers::{JournalAccess, notify::NotifyAccess};
use quantick_control_host::journal::NewEvent;

use super::ControlAccess;
use crate::metrics;

impl<W: ?Sized + 'static> NotifyAccess for ControlAccess<W> {
    fn allow_notification(&mut self, actor: &ActorContext) -> Result<(), Duration> {
        self.seat.allow_notification(actor)
    }

    /// Journaled at the moment it is recorded, by the window's clock.
    fn record_event(&mut self, event: NewEvent) {
        ControlAccess::append_event(self, event);
    }
}

impl<W: ?Sized + 'static> JournalAccess for ControlAccess<W> {
    fn record_event(&mut self, event: NewEvent) -> WireU64 {
        self.append_event(event)
    }
    fn now_unix_ms(&self) -> i64 {
        metrics::wall_clock_ms()
    }
    fn recorded_actor(&self) -> Option<(ActorKind, &str)> {
        self.recorded_author()
            .map(|recorded| (recorded.actor_kind, recorded.client_name.as_str()))
    }
}
