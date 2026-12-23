//! The two sides of the order-flow pane.

/// One of the two sides of the flow pane, as its header's switches name them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaneSide {
    /// The candles side.
    Trail,
    Tape,
}
