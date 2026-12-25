//! The egui readback a native capture is answered by, pinned to one market window.
//!
//! Immediate Glow child viewports do not service Screenshot commands in eframe
//! 0.29. A child target captures only its requested final paint, using the
//! same renderer readback as the root Screenshot path. No callbacks or GPU
//! reads run idle. The waiters and the frames they wait on are the gateway's,
//! in `quantick_shell_runtime::control_hosting::gateway`.
use super::control_host::ControlAccess;
use crate::app::ControlWindow;
use eframe::egui;
use quantick_control::wire::WireU64;
use quantick_control_wire::evidence::{RawScreenshot, ScreenshotPixels};
use quantick_shell_runtime::window_capture::{CaptureTarget, ChildCapture, PaintedScene};
use std::sync::Arc;

/// Called inside the matching native viewport before its new paint changes geometry.
pub(crate) fn harvest_screenshot(
    access: &mut ControlAccess,
    app: &mut ControlWindow,
    ctx: &egui::Context,
) {
    let window = WireU64::new(app.tab_reads().tabs().windows().presented().0);
    let viewport = ctx.viewport_id();
    // Taken whether or not a capture is armed: 0.29's screenshot event
    // lived one pass, and a stale image must not answer a later request.
    let shot = ctx
        .data_mut(|data| data.remove_temp::<Option<Shot>>(shot_id()))
        .flatten();
    let Some(scale) = access.armed_scale(window) else {
        return;
    };
    let shot = shot.filter(|(from, _)| *from == viewport);
    let taken = shot.map(|(_, image)| raw_screenshot(window, &image, scale));
    if let Some(raw) = taken {
        access.accept_screenshot(app, window, window, raw);
    }
}

fn raw_screenshot(window: WireU64, image: &Arc<egui::ColorImage>, scale: f32) -> RawScreenshot {
    let image = Arc::clone(image);
    RawScreenshot {
        window_id: Some(window),
        source_window_id: Some(window),
        width_px: u32::try_from(image.resolution()[0]).unwrap_or(0),
        height_px: u32::try_from(image.resolution()[1]).unwrap_or(0),
        pixels_per_point: scale,
        rgba: ScreenshotPixels::new(move || {
            (image.pixels().iter())
                .flat_map(egui::Color32::to_srgba_unmultiplied)
                .collect()
        }),
    }
}

/// Arm `target.window` when this pass paints its own native framebuffer, and
/// ask that framebuffer for its pixels: the root through egui's screenshot,
/// a child through its final paint.
pub(crate) fn request_capture(ctx: &egui::Context, target: CaptureTarget<'_>) {
    let window = target.window;
    let expected = crate::app::native_windows::viewport(
        quantick_workspace::arrangement::windows::WindowId(window.get()),
    );
    // An embedded fallback is not a native framebuffer for this window.
    if ctx.viewport_id() != expected {
        return;
    }
    let painted = PaintedScene {
        scene: (target.scene)(),
        pixels_per_point: ctx.pixels_per_point(),
    };
    if window.get() == 0 {
        target.arm_root(painted);
        request_screenshot(ctx, ctx.viewport_id());
    } else {
        let capture = target.arm_child(painted);
        queue_rendered_capture(ctx, window, capture);
    }
    ctx.request_repaint();
}

fn queue_rendered_capture(ctx: &egui::Context, window: WireU64, capture: ChildCapture) {
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Debug,
        egui::Id::unique("native_capture_final_paint"),
    ));
    // Appended after all target drawing; Debug is egui's last paint order.
    // Explicitly place this final layer above any debug layers already drawn.
    ctx.move_to_top(painter.layer_id());
    painter.add(egui::PaintCallback {
        rect: ctx.content_rect(),
        callback: Arc::new(eframe::egui_glow::CallbackFn::new(move |info, painter| {
            let size = info.screen_size_px;
            let scale = info.pixels_per_point;
            capture.publish(size, || {
                let image = Arc::new(painter.read_screen_rgba(size));
                (image.resolution() == [size[0] as usize, size[1] as usize])
                    .then(|| raw_screenshot(window, &image, scale))
            });
        })),
    });
}

/// A viewport's pixels as its renderer read them back.
type Shot = (egui::ViewportId, Arc<egui::ColorImage>);

/// Ask `viewport` for its pixels. egui 0.38 answers through a callback after
/// the paint, not as an input event; the image waits in the context for the
/// next pass's [`harvest_screenshot`], which takes it whichever viewport that
/// pass paints, as 0.29's one-pass event was.
fn request_screenshot(ctx: &egui::Context, viewport: egui::ViewportId) {
    let sink = ctx.clone();
    let answer = egui::ScreenshotCallback::new(move |image| {
        deliver_screenshot(&sink, viewport, image);
        sink.request_repaint_of(viewport);
    });
    ctx.send_viewport_cmd_to(viewport, egui::ViewportCommand::Screenshot(answer));
}

/// Leave `viewport`'s pixels for the next pass to harvest.
pub(crate) fn deliver_screenshot(
    ctx: &egui::Context,
    viewport: egui::ViewportId,
    image: Arc<egui::ColorImage>,
) {
    ctx.data_mut(|data| data.insert_temp::<Option<Shot>>(shot_id(), Some((viewport, image))));
}

fn shot_id() -> egui::Id {
    egui::Id::unique("control_screenshot")
}
