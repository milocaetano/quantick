//! The seam between the venue's decisions and the session that carries them.

use quantick_plugin_protocol::{HostToPluginMsg, PluginExecution, PluginToHostMsg};

/// Something a session observed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExecEvent {
    /// A plugin said `hello` with this `execution` object, which the link
    /// validated: a new session, whose number no other one has.
    Connected {
        session: u64,
        execution: PluginExecution,
    },
    /// One message after the `hello`, each `pong` included: any is a sign of life.
    Message(Box<PluginToHostMsg>),
    /// A line was refused and dropped: its `type`, when that much was read. It
    /// may have been a fill, a position, or the account itself.
    Refused { kind: Option<String> },
    /// The session ended. A new one may follow.
    Disconnected,
}

/// Carries messages to the plugin and back. Neither call blocks.
pub trait ExecLink: Send {
    /// Queue one message for `session`, or drop it when that one has ended: it
    /// never reaches another. The venue reads the [`ExecEvent::Disconnected`]
    /// that follows as "it may have arrived". The link sends `ping` by itself.
    fn send(&mut self, session: u64, message: HostToPluginMsg);

    /// Append everything observed since the last poll, in order.
    fn poll(&mut self, out: &mut Vec<ExecEvent>);

    /// Why no entry may leave now for a reason of the link's own. Exits and reads
    /// never ask.
    fn entry_block(&self) -> Option<&'static str> {
        None
    }

    /// Whether the session still takes an exit. One that was told to end takes
    /// nothing more, though its [`ExecEvent::Disconnected`] is yet to come.
    fn takes_exits(&self) -> bool {
        true
    }

    /// Whether no session follows this one: the app is closing.
    fn ends_for_good(&self) -> bool {
        false
    }

    /// Told after every act whether an exit has yet to leave the venue, a close to be
    /// answered or a stop to be confirmed. A link that ends its session gives them
    /// time first.
    fn hold_end(&mut self, _hold: bool) {}
}
