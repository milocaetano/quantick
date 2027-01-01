//! What the data plugins that read a public venue share. It knows no venue:
//! each plugin keeps its own requests, parsing and pages.

pub mod backoff;
pub mod candles;
pub mod connect;
pub mod list;
pub mod plan;
