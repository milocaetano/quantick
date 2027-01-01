//! What a venue task says, stamped with which spawn of its symbol it is, so an
//! ended one's late frames are not sent.

use quantick_plugin_kit::session;
pub use quantick_plugin_kit::session::Task;
use quantick_plugin_protocol::{PluginNoticeLevel, PluginToHostMsg};
use tokio::sync::mpsc::Sender;

#[derive(Clone)]
pub struct Outbound {
    pub epoch: u64,
    pub frames: Sender<(u64, PluginToHostMsg)>,
}

impl Outbound {
    /// `None` once nothing listens.
    pub async fn send(&self, message: PluginToHostMsg) -> Option<()> {
        self.frames.send((self.epoch, message)).await.ok()
    }

    pub async fn notice(
        &self,
        level: PluginNoticeLevel,
        symbol: &str,
        headline: Option<String>,
    ) -> Option<()> {
        self.send(session::notice(level, symbol, headline)).await
    }
}
