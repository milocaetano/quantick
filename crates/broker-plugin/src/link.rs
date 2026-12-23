//! The seam between the venue's decisions and the session that carries them.

use quantick_plugin_protocol::{HostToPluginMsg, PluginExecution, PluginToHostMsg};

/// Something the session observed since it was last polled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExecEvent {
    /// A plugin said hello with this `execution` object. A new session.
    Connected(PluginExecution),
    /// One message after the hello, a `pong` included: any of them is a sign
    /// of life.
    Message(Box<PluginToHostMsg>),
    /// The session ended. A new one may follow.
    Disconnected,
}

/// Carries messages to the plugin and back. Neither call blocks.
pub trait ExecLink: Send {
    /// Queue one message for the session the plugin is on now. With none it is
    /// dropped, never kept for the next: the venue reads the coming
    /// [`ExecEvent::Disconnected`] as "outcome unknown".
    fn send(&mut self, message: HostToPluginMsg);

    /// Append everything observed since the last poll, in order.
    fn poll(&mut self, out: &mut Vec<ExecEvent>);
}
