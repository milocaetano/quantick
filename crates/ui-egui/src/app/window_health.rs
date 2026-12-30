//! The window's side of the health reading: the geometry the summary asks
//! of the window.

use eframe::egui;

use quantick_chart::health_summary::WindowGeometry;
use quantick_platform::ClientProbe;
use quantick_shell_runtime::window_capture::{CaptureTarget, WindowCapture};

/// The window the summary reads: egui's context and the platform's probe.
pub(super) struct WindowReads<'a> {
    pub(super) ctx: &'a egui::Context,
    pub(super) surface: Option<&'a ClientProbe>,
}

impl WindowCapture for WindowReads<'_> {
    fn geometry(&self) -> WindowGeometry {
        // Read outside the `input` closure: egui holds one lock for the whole
        // of it, and reaching back into the context from inside deadlocks.
        let zoom = self.ctx.zoom_factor();
        let client = self.surface.and_then(ClientProbe::client_size_px);
        let (screen, scale, native_scale) = self.ctx.input(|input| {
            let size = input.content_rect().size();
            let native_scale = input.viewport().native_pixels_per_point;
            ([size.x, size.y], input.pixels_per_point(), native_scale)
        });
        WindowGeometry {
            screen,
            client,
            scale,
            native_scale,
            zoom,
        }
    }
    fn request_capture(&self, target: CaptureTarget<'_>) {
        super::screenshot::request_capture(self.ctx, target);
    }
}
