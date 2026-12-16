//! The live workload quantick supports, as the window reads it: the figures
//! and the caps they imply live in `quantick-backpressure`'s `envelope`,
//! beside the queue discipline that holds them. These are the ones the
//! window's workers and its health summary name.

pub use quantick_backpressure::envelope::INDICATOR_EVENT_QUEUE;
pub use quantick_backpressure::envelope::watch::{EnvelopeReading, EnvelopeWatch, rate_class};
