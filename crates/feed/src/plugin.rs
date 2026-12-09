//! Feed-host adapter for out-of-process provider plugins (`ProviderKind::Plugin`).
//!
//! Stage 1 returns an honest empty/attention [`FeedHandle`] backed by
//! [`quantick_feed_plugin::PluginHostPlaceholder`] until Stage 2 lands child
//! process supervision and TCP NDJSON framing.

use tokio::sync::mpsc;

use crate::{FeedHandle, FeedNotice, config::ProviderKind, fixed_capabilities, unsplit_latency};

/// Spawn a placeholder handle for a plugin-backed feed.
#[must_use]
pub fn spawn(symbol: &str) -> FeedHandle {
    let placeholder = quantick_feed_plugin::PluginHostPlaceholder::new(symbol);
    let (_events_tx, events) = mpsc::channel(1);
    let (_book_tx, book_events) = mpsc::channel(1);
    let (notices_tx, notices) = mpsc::channel(4);
    let (commands, _commands_rx) = mpsc::channel(1);

    let (headline, next_step) = placeholder.attention_message();
    let _ = notices_tx.try_send(FeedNotice::attention(headline, next_step));

    FeedHandle {
        events,
        book_events,
        notices,
        capabilities: fixed_capabilities(ProviderKind::Plugin.capabilities()),
        latency: unsplit_latency(),
        commands,
        replay: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugin_spawn_emits_honest_attention_and_conservative_capabilities() {
        let mut handle = spawn("WINZ26");
        let notice = handle.notices.try_recv().expect("attention notice queued");
        assert!(matches!(
            notice,
            FeedNotice::Attention { headline, .. } if headline.contains("WINZ26")
        ));
        let caps = *handle.capabilities.borrow();
        assert!(caps.transport);
        assert!(!caps.book_capture);
        assert!(!caps.order_routing);
    }
}
