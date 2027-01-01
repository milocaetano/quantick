//! How a tab, or a candle request on its own, joins a running hub.

use std::sync::atomic::Ordering;

use tokio::sync::{mpsc, watch};

use super::{
    BOOK_EVENT_CHANNEL_CAPACITY, HubControl, NEXT_SUBSCRIBER_ID, PluginSessionHub,
    PluginSubscription, SubscriberCommand,
};
use crate::PluginError;

impl PluginSessionHub {
    /// End the session unless something ever subscribed to it, as the hub
    /// judges in the order it was told: a subscription sent before this keeps
    /// it. `true` once it ended. Whoever keeps the hub for others to subscribe
    /// to must hold them off until this returns.
    pub async fn end_unless_subscribed(&self) -> bool {
        let (reply, ended) = tokio::sync::oneshot::channel();
        let asked = HubControl::EndUnlessSubscribed { reply };
        if self.control_tx.send(asked).await.is_err() {
            return true;
        }
        let ended = ended.await.unwrap_or(true);
        if ended {
            self.control_tx.closed().await;
        }
        ended
    }

    /// Subscribe a chart tab to `symbol` on this shared plugin session.
    ///
    /// # Errors
    ///
    /// Returns an error if the hub session has already shut down.
    pub fn subscribe(
        &self,
        symbol: impl Into<String>,
        backfill_count: Option<usize>,
    ) -> Result<PluginSubscription, PluginError> {
        self.attach(symbol.into(), backfill_count, false)
    }

    /// A subscriber of `symbol` for candle requests alone: no
    /// `subscribe_tape` goes out for it.
    ///
    /// # Errors
    ///
    /// As [`Self::subscribe`].
    pub fn subscribe_candles(
        &self,
        symbol: impl Into<String>,
    ) -> Result<PluginSubscription, PluginError> {
        self.attach(symbol.into(), None, true)
    }

    fn attach(
        &self,
        symbol: String,
        backfill_count: Option<usize>,
        candles_only: bool,
    ) -> Result<PluginSubscription, PluginError> {
        let sub_id = NEXT_SUBSCRIBER_ID.fetch_add(1, Ordering::Relaxed);
        let (events_tx, events) = mpsc::channel(2048);
        let (book_tx, book_events) = mpsc::channel(BOOK_EVENT_CHANNEL_CAPACITY);
        let (notices_tx, notices) = mpsc::channel(32);
        let (caps_tx, capabilities) = watch::channel(self.initial_caps);
        let (commands, mut commands_rx) = mpsc::channel::<SubscriberCommand>(64);

        self.control_tx
            .try_send(HubControl::Subscribe {
                sub_id,
                symbol,
                backfill_count,
                candles_only,
                events_tx,
                book_tx,
                notices_tx,
                caps_tx,
            })
            .map_err(|err| match err {
                mpsc::error::TrySendError::Full(_) => PluginError::ControlQueueFull {
                    plugin_id: self.plugin_id.clone(),
                },
                mpsc::error::TrySendError::Closed(_) => PluginError::SessionClosed {
                    plugin_id: self.plugin_id.clone(),
                },
            })?;

        let control_tx = self.control_tx.clone();
        tokio::spawn(async move {
            while let Some(command) = commands_rx.recv().await {
                if control_tx
                    .send(HubControl::Command { sub_id, command })
                    .await
                    .is_err()
                {
                    return;
                }
            }
            let _ = control_tx.send(HubControl::Unsubscribe { sub_id }).await;
        });

        Ok(PluginSubscription {
            events,
            book_events,
            notices,
            capabilities,
            commands,
        })
    }
}
