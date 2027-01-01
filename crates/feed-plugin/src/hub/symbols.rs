//! One `list_symbols` request over a running session, answered once.

use quantick_sources::plugin::{HostToPluginMsg, PluginSymbolInfoWire};
use tokio::sync::oneshot;

use super::{HubActor, HubControl, PluginSessionHub};
use crate::PluginError;

/// Why a plugin could not list its markets, in its own words.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct SymbolsRefused(pub String);

/// The markets a plugin answered with, or its refusal.
pub type SymbolsAnswer = Result<Vec<PluginSymbolInfoWire>, SymbolsRefused>;

impl PluginSessionHub {
    /// Ask the plugin for the markets matching `query`. The receiver fails
    /// when the session ends first; dropping it forgets the request.
    ///
    /// # Errors
    ///
    /// The session has shut down, or its control queue is full.
    pub fn list_symbols(
        &self,
        query: &str,
    ) -> Result<oneshot::Receiver<SymbolsAnswer>, PluginError> {
        let (reply, answer) = oneshot::channel();
        let query = query.to_owned();
        let sent = self
            .control_tx
            .try_send(HubControl::ListSymbols { query, reply });
        sent.map_err(|error| {
            let plugin_id = self.plugin_id.clone();
            match error {
                tokio::sync::mpsc::error::TrySendError::Full(_) => {
                    PluginError::ControlQueueFull { plugin_id }
                }
                tokio::sync::mpsc::error::TrySendError::Closed(_) => {
                    PluginError::SessionClosed { plugin_id }
                }
            }
        })?;
        Ok(answer)
    }
}

impl HubActor {
    pub(super) async fn ask_symbols(
        &mut self,
        query: String,
        reply: oneshot::Sender<SymbolsAnswer>,
    ) {
        self.pending_symbols.retain(|_, reply| !reply.is_closed());
        let request_id = self.allocate_request_id();
        let msg = HostToPluginMsg::ListSymbols {
            request_id,
            query: Some(query),
        };
        if self.writer.send(&msg).await.is_ok() {
            self.pending_symbols.insert(request_id, reply);
        }
    }

    pub(super) fn answer_symbols(
        &mut self,
        request_id: u64,
        symbols: Vec<PluginSymbolInfoWire>,
        error: Option<String>,
    ) {
        if let Some(reply) = self.pending_symbols.remove(&request_id) {
            let _ = reply.send(error.map_or(Ok(symbols), |why| Err(SymbolsRefused(why))));
        }
    }
}
