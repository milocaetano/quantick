//! What the runtime asks of the window when a gesture needs what only the
//! window has: a reading of the painted window, never a painted surface.
//!
//! Contract: every method is called on a gesture or at summary cadence,
//! never on every frame. The shell that paints implements it once over its
//! own context; the runtime holds it as `&dyn WindowCapture`.

use quantick_chart::health_summary::WindowGeometry;
use quantick_control::wire::WireU64;
use quantick_control_host::window_capture::WindowFrames;
use quantick_control_wire::{evidence::RawScreenshot, scene::SceneSnapshot};

/// The window's readings the runtime cannot take itself.
pub trait WindowCapture {
    /// The window's geometry, from the toolkit and the platform's own answer.
    fn geometry(&self) -> WindowGeometry;
    /// Queue a picture of `target.window`'s next paint, when the pass lending
    /// this paints that window's own framebuffer; otherwise arm nothing.
    /// Answered on a later frame through the gateway's capture queue: the
    /// root's picture by the window's harvest of it, a child's through
    /// `target.delivery`. Called while a capture waits on that window.
    fn request_capture(&self, target: CaptureTarget<'_>);
}

/// One capture the gateway asks a painting pass for.
pub struct CaptureTarget<'a> {
    pub window: WireU64,
    /// The scene the capture is stamped with, read only once the pass arms.
    pub scene: &'a dyn Fn() -> SceneSnapshot,
    /// The gateway's frames, armed with the scene and the pass's scale.
    pub frames: &'a mut CaptureFrames,
    /// Where a child window's final paint hands its pixels back.
    pub delivery: &'a crossbeam_channel::Sender<RenderedFrame>,
}

/// The frames a capture waits on, keyed by window.
pub type CaptureFrames = WindowFrames<PaintedScene, RawScreenshot>;

/// The scene an armed capture is stamped with, and the scale it painted at.
pub struct PaintedScene {
    pub scene: SceneSnapshot,
    pub pixels_per_point: f32,
}

/// A child window's final paint, read back for the frame armed under
/// `generation`.
pub struct RenderedFrame {
    pub window: WireU64,
    pub generation: u64,
    pub raw: RawScreenshot,
}
