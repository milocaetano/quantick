//! A plugin with no process behind it, for tests here and in the crates that
//! wire the venue. It decides nothing: a test says what the plugin answers and
//! reads back what the venue sent.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use quantick_plugin_protocol::{HostToPluginMsg, PluginExecution, PluginToHostMsg};

use crate::link::{ExecEvent, ExecLink};

#[derive(Debug, Default)]
struct Wire {
    inbound: Vec<ExecEvent>,
    sent: Vec<HostToPluginMsg>,
    connected: bool,
}

/// The link end the venue owns.
#[derive(Debug)]
pub struct FakePlugin(Arc<Mutex<Wire>>);

/// The test's end: what the plugin says, and what it was sent.
#[derive(Debug, Clone)]
pub struct FakePluginHandle(Arc<Mutex<Wire>>);

fn lock(wire: &Mutex<Wire>) -> MutexGuard<'_, Wire> {
    wire.lock().unwrap_or_else(PoisonError::into_inner)
}

impl FakePlugin {
    /// A link and the handle that scripts it.
    #[must_use]
    pub fn new() -> (Self, FakePluginHandle) {
        let wire = Arc::new(Mutex::new(Wire::default()));
        (Self(Arc::clone(&wire)), FakePluginHandle(wire))
    }
}

impl ExecLink for FakePlugin {
    fn send(&mut self, message: HostToPluginMsg) {
        let mut wire = lock(&self.0);
        if wire.connected {
            wire.sent.push(message);
        }
    }

    fn poll(&mut self, out: &mut Vec<ExecEvent>) {
        out.append(&mut lock(&self.0).inbound);
    }
}

impl FakePluginHandle {
    /// A plugin process says hello.
    pub fn connect(&self, execution: PluginExecution) {
        let mut wire = lock(&self.0);
        wire.connected = true;
        wire.inbound.push(ExecEvent::Connected(execution));
    }

    /// The session drops.
    pub fn disconnect(&self) {
        let mut wire = lock(&self.0);
        wire.connected = false;
        wire.inbound.push(ExecEvent::Disconnected);
    }

    /// The plugin sends one message.
    pub fn say(&self, message: PluginToHostMsg) {
        let event = ExecEvent::Message(Box::new(message));
        lock(&self.0).inbound.push(event);
    }

    /// Every message delivered since the last call, oldest first.
    pub fn take_sent(&self) -> Vec<HostToPluginMsg> {
        std::mem::take(&mut lock(&self.0).sent)
    }
}
