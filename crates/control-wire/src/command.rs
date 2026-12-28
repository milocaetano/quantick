//! A command by name: the typed id a surface and an agent reach one
//! registered call by, and one invocation of it.
//!
//! Contract: a [`CommandId`] names a capability and the input type its call
//! decodes, so a surface cannot build an [`Invoke`] whose input the call
//! would not read. An [`Invoke`] carries the input already encoded, because
//! the registry every caller goes through takes JSON; the shell runs it as
//! the trader's hand through that registry, so a click and an agent's call
//! journal the same row.
//! Owner: `quantick-control-wire`; families declare their ids beside their
//! other wire constants.

use std::marker::PhantomData;

use quantick_control_host::authority::CAPABILITY_VERSION;
use serde::Serialize;
use serde_json::Value;

use quantick_engine::invariant::Invariant as _;

/// One registered call, named with the input it decodes.
pub struct CommandId<I> {
    pub id: &'static str,
    pub version: u32,
    input: PhantomData<fn(I)>,
}

impl<I> CommandId<I> {
    /// The call registered under `id` at the published capability version.
    #[must_use]
    pub const fn new(id: &'static str) -> Self {
        Self::versioned(id, CAPABILITY_VERSION)
    }

    /// The call registered under `id` at `version`, for a call published past
    /// the first version.
    #[must_use]
    pub const fn versioned(id: &'static str, version: u32) -> Self {
        Self {
            id,
            version,
            input: PhantomData,
        }
    }
}

impl<I> Clone for CommandId<I> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<I> Copy for CommandId<I> {}

/// One command a surface asked the shell to run as the trader's hand.
#[derive(Clone, Debug, PartialEq)]
pub struct Invoke {
    pub id: &'static str,
    pub version: u32,
    pub input: Value,
}

impl Invoke {
    /// `command` with `input`, encoded as the registry reads it.
    #[must_use]
    pub fn new<I: Serialize>(command: CommandId<I>, input: &I) -> Self {
        Self {
            id: command.id,
            version: command.version,
            input: serde_json::to_value(input).invariant("a command input encodes as JSON"),
        }
    }
}
