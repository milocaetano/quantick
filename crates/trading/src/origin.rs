//! Who an order was placed for: the trader's own hand, or an agent.
//!
//! A fill an agent caused must never read as one the trader caused, so the
//! simulator stamps every entry it accepts with the origin it was told, the
//! position takes its opening order's, and the round trip it closes into
//! carries the position's. A venue that cannot say who placed an order (a
//! broker reporting its own fills) leaves the origin unrecorded, never
//! guessed.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Who caused an order, and so the position and round trip it opened.
#[derive(
    Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum TradeOrigin {
    /// The trader's own hand on the window.
    Trader,
    /// An agent or automation over the control plane, named by the client
    /// name it connected with.
    Agent(String),
}
