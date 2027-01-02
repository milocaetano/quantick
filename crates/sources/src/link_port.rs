//! The tab's runtime door to its feed: what it pulls and what it asks.
//!
//! Contract: a feed host implements [`LinkPort`] over whatever carries its
//! events — channels and threads in `quantick-feed`, a queue in a test. The
//! tab state pulls through it and never names the carrier, so it stays
//! headless. Every pull answers at once: [`Pull::Empty`] is a quiet feed, never
//! a wait, and [`Pull::Closed`] is a feed that is gone. Readings that change
//! while nothing is pulled (capabilities, latency, the replay playhead) are
//! not here: the host tells them to the tab once a tick.

use crate::feed_event::{FeedEvent, FeedNotice};
use crate::link_request::{Delivery, LinkRequest};

/// What one pull from a feed channel found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pull<T> {
    /// The next item, in channel order.
    Item(T),
    /// Nothing waiting this frame.
    Empty,
    /// The channel is closed: the feed that fed it is gone.
    Closed,
}

/// A running feed as the tab pulls from it and asks of it.
pub trait LinkPort {
    /// One depth event, as the host's book takes it.
    type Depth;
    /// The running session's next event.
    fn next_event(&mut self) -> Pull<FeedEvent>;
    /// The next depth event on the book channel.
    fn next_depth(&mut self) -> Pull<Self::Depth>;
    /// How many depth events wait on the book channel.
    fn book_queue_len(&self) -> usize;
    /// The next notice the feed sent; `None` when none waits or the channel
    /// is closed — a feed with nothing to report.
    fn next_notice(&mut self) -> Option<FeedNotice>;
    /// Put `request` on the feed's command channel without waiting; say what
    /// the channel did with it.
    fn request(&mut self, request: LinkRequest) -> Delivery;
    /// Take over from `previous`, this tab's port on the same market, what
    /// outlives a respawn of the feed. A host with nothing such does nothing.
    fn succeed(&mut self, _previous: &mut Self) {}
}
