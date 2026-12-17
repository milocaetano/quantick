//! What the runtime asks of the window when a gesture needs what only the
//! window has: a reading of the painted window, never a painted surface.
//!
//! Contract: every method is called on a gesture or at summary cadence,
//! never on every frame. The shell that paints implements it once over its
//! own context; the runtime holds it as `&dyn WindowCapture`.

use quantick_chart::health_summary::WindowGeometry;

/// The window's readings the runtime cannot take itself.
pub trait WindowCapture {
    /// The window's geometry, from the toolkit and the platform's own answer.
    fn geometry(&self) -> WindowGeometry;
}
