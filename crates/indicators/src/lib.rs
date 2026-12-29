//! quantick-indicators — engine bars in, plot series out.
//!
//! The indicator runtime: the commit/preview contract ([`Indicator`]), plot
//! and input models, the incremental `ta` kernels and the multi-indicator
//! host. A pure domain crate: no UI, no network, no async, no threads, no
//! wall clock. JavaScript indicators ([`javascript`]) run on the engine the
//! shell lends through [`script_runtime`]; this crate links none.
//!
//! An [`Indicator`] consumes [`IndicatorBar`]s (engine
//! [`Bar`](quantick_engine::Bar)s converted once at the crate boundary) and
//! commits plot rows into a [`PlotBuffer`], the only store of committed
//! values; chart, backtester and bot read the same columns.
//!
//! # Determinism rules
//!
//! Same bars in, same plots out, bit-exact, on every platform:
//!
//! - no wall clock, no randomness, no iteration-order-dependent output;
//! - IEEE-754 `+ - * /`, `sqrt` and comparisons only; transcendentals go
//!   through the libm wrapper [`fmath`], never `f64::powf` & co. (a test
//!   scans this crate's sources for them);
//! - `na` is `f64::NAN`; kernels propagate it Pine-style;
//! - guarded by [`golden`] tests that replay fixed fixtures twice and require
//!   byte-identical plot output.

pub mod fmath;
pub mod golden;
pub mod javascript;
pub mod native;
pub mod script_flow;
pub mod script_runtime;
pub mod ta;

mod bar;
mod footprint_bar;
mod host;
mod indicator;
mod input;
mod objects;
mod output;
mod script_drawings;

pub use bar::IndicatorBar;
pub use footprint_bar::{FootprintBar, HostBar};
pub use host::{IndicatorHost, InstanceId};
pub use indicator::{Ctx, EvalError, FiredAlert, Indicator, IndicatorDescriptor, ScriptAlarm};
pub use input::{
    BoundInputs, InputDetails, InputSpec, InputValue, Looser, SourceId, bind_by_name,
    bind_by_position, carry_by_name,
};
pub use objects::{
    Anchor, Area, AtLimit, DrawStatus, Drawing, MAX_DRAW_CALLS_PER_BAR, MAX_DRAWINGS_PER_KIND,
    MAX_KEY_CHARS, MAX_TEXT_CHARS, ObjectSnapshot, ObjectStore, Shape, TextAnchor, TextSize,
};
pub use output::{
    FillSpec, MarkerLocation, MarkerShape, MarkerSpec, PlotBuffer, PlotId, PlotSpec, PlotStyle,
    PreviewFrame, Rgba8, resolve_bar_paint,
};
