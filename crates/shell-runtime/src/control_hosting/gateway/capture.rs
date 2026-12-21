//! Native frame admission and delivery, pinned to one market window.
//!
//! The waiters and the frames they wait on. Which pass paints a window's own
//! framebuffer, and how its pixels are read back, is the window's
//! [`WindowCapture::request_capture`]; the root's picture comes back through
//! the window's harvest ([`ControlAccess::accept_screenshot`]), a child's
//! through the rendered-frame queue. No callbacks or GPU reads run idle.
use super::{
    CONTROL_MAX_SCREENSHOT_WAITERS, CONTROL_SCREENSHOT_GRACE_MS, ControlAccess, GatewayWindow,
    SCREENSHOT_NOTICE, UiRequest,
};
use crate::metrics::instant_now;
use crate::window_capture::{CaptureFrames, CaptureTarget, RenderedFrame, WindowCapture};
use quantick_control::{
    limits::{CONTROL_UI_BUDGET_US, CONTROL_UI_MAX_REQUESTS_PER_FRAME},
    wire::WireU64,
};
use quantick_control_handlers::notify::toast;
use quantick_control_wire::evidence::RawScreenshot;
use quantick_control_wire::scene::SceneSnapshot;
use quantick_gateway::elapsed_us_since;
use std::time::{Duration, Instant};

/// One UI-frame owner, docked on ControlAccess as a single field.
pub(super) struct CaptureService {
    pub screenshot: Option<RawScreenshot>,
    pub frames: CaptureFrames,
    pub rendered_tx: crossbeam_channel::Sender<RenderedFrame>,
    pub rendered_rx: crossbeam_channel::Receiver<RenderedFrame>,
    pub served: usize,
    pub service_us: u64,
    pub awaiting: std::collections::VecDeque<UiRequest>,
    #[cfg(any(feature = "control-harness", feature = "test-support"))]
    pub local_window: Option<WireU64>,
}
impl Default for CaptureService {
    fn default() -> Self {
        let (rendered_tx, rendered_rx) = crossbeam_channel::bounded(CONTROL_MAX_SCREENSHOT_WAITERS);
        Self {
            screenshot: None,
            frames: Default::default(),
            rendered_tx,
            rendered_rx,
            served: 0,
            service_us: 0,
            awaiting: Default::default(),
            #[cfg(any(feature = "control-harness", feature = "test-support"))]
            local_window: None,
        }
    }
}

pub(super) fn unpainted_scene<W: GatewayWindow + ?Sized>(
    app: &W,
    window: WireU64,
) -> SceneSnapshot {
    let tabs = app.control_tabs();
    SceneSnapshot {
        window_id: Some(window),
        active_tab_id: WireU64::new(tabs.active_id()),
        active_surface: Default::default(),
        focused_pane_id: None,
        focused_pane_side: quantick_control_handlers::tab_doors::pane_side_dto(
            tabs[tabs.active_index()].focused_side(),
        ),
        controls: Vec::new(),
        covered_regions: Vec::new(),
        coverage: quantick_control::wire::unavailable("window_frame_not_delivered"),
    }
}

/// The window a pass paints, by the id its tabs present it under.
fn presented<W: GatewayWindow + ?Sized>(app: &W) -> WireU64 {
    WireU64::new(app.control_tabs().windows().presented().0)
}

impl<W: ?Sized + 'static> ControlAccess<W> {
    #[cfg(any(feature = "control-harness", feature = "test-support"))]
    pub fn has_screenshot(&self) -> bool {
        self.captures.frames.has_image(WireU64::new(0)) || self.captures.screenshot.is_some()
    }
    #[cfg(any(feature = "control-harness", feature = "test-support"))]
    pub fn readable_scopes(&self) -> Vec<quantick_control::id::SnapshotScopeId> {
        self.contract.readable_scopes(self.seat.scopes())
    }
    #[cfg(any(feature = "control-harness", feature = "test-support"))]
    pub fn grants_screenshot(&self) -> bool {
        self.seat.scopes().iter().any(|permission| {
            permission.as_str() == quantick_control_wire::evidence::SCREENSHOT_PERMISSION_ID
        })
    }
    /// Cheap on an idle viewport: no tree, strings, or event scan without a waiter.
    pub fn needs_window_frame(&self) -> bool {
        !self.captures.awaiting.is_empty() || self.captures.frames.any_armed()
    }
    /// The scale `window`'s armed capture painted at; `None` when no capture
    /// is armed on it, and a picture of it is no one's.
    pub fn armed_scale(&self, window: WireU64) -> Option<f32> {
        (self.captures.frames.armed(window))
            .then(|| self.captures.frames.scene(window))
            .flatten()
            .map(|painted| painted.pixels_per_point)
    }
    pub(super) fn prune_frames(&mut self) {
        let waiting = &self.captures.awaiting;
        let seat = &self.seat;
        #[cfg(any(feature = "control-harness", feature = "test-support"))]
        let local = self.captures.local_window;
        self.captures.frames.retain(|window| {
            #[cfg(any(feature = "control-harness", feature = "test-support"))]
            if local == Some(window) {
                return true;
            }
            waiting
                .iter()
                .any(|request| request.window_id == Some(window) && seat.admit(request).is_ok())
        });
    }

    pub(super) fn forget_evidence(&mut self) {
        self.evidence.clear();
        self.captures.screenshot = None;
        self.captures.frames.clear();
        #[cfg(any(feature = "control-harness", feature = "test-support"))]
        {
            self.captures.local_window = None;
        }
        self.captures.awaiting.clear();
    }
    fn give_up_at(request: &UiRequest) -> Instant {
        request
            .deadline
            .checked_sub(Duration::from_millis(CONTROL_SCREENSHOT_GRACE_MS))
            .unwrap_or(request.deadline)
    }
    /// Admit only once. The target has already been pinned on the UI thread.
    pub(super) fn defer_for_screenshot(&mut self, request: &UiRequest) -> bool {
        request.window_id.is_some()
            && request.prepared.dispatch.needs_paint()
            && self.captures.awaiting.len()
                < quantick_control::limits::CONTROL_REQUEST_QUEUE_CAPACITY
            && (!request.prepared.dispatch.needs_screenshot()
                || self
                    .captures
                    .awaiting
                    .iter()
                    .filter(|pending| pending.prepared.dispatch.needs_screenshot())
                    .count()
                    < CONTROL_MAX_SCREENSHOT_WAITERS)
    }
}

impl<W: GatewayWindow + ?Sized> ControlAccess<W> {
    /// Arm the presented window for the harness's own capture and ask the
    /// pass painting it for its pixels; the window harvests first.
    #[cfg(any(feature = "control-harness", feature = "test-support"))]
    pub fn service_screenshot(&mut self, app: &mut W, capture: &dyn WindowCapture) {
        let window = *self
            .captures
            .local_window
            .get_or_insert_with(|| presented(app));
        if !self.captures.frames.has_image(window) {
            self.request_capture(app, capture, window);
        }
    }
    /// Claim the pixels the window read back for `target`, telling the trader.
    pub fn accept_screenshot(
        &mut self,
        app: &mut W,
        target: WireU64,
        source: WireU64,
        raw: RawScreenshot,
    ) {
        if self.captures.frames.accept(target, source, raw) {
            toast(app, SCREENSHOT_NOTICE.to_owned());
        }
    }
    /// Deadline, authority and closed-target checks run even if that target cannot paint.
    pub(super) fn serve_awaiting_screenshot(
        &mut self,
        app: &mut W,
        frame_started: Instant,
    ) -> usize {
        let mut served = 0;
        let mut waiting = std::mem::take(&mut self.captures.awaiting);
        while let Some(request) = waiting.pop_front() {
            let invalid = self.seat.admit(&request).is_err()
                || request.deadline <= instant_now()
                || request
                    .window_id
                    .is_some_and(|window| app.pin_capture_window(Some(window)).is_err());
            let image = request.prepared.dispatch.needs_screenshot()
                && request
                    .window_id
                    .is_some_and(|window| self.captures.frames.has_image(window));
            let due = request.prepared.dispatch.needs_screenshot()
                && instant_now() >= Self::give_up_at(&request);
            if !(invalid || image || due)
                || served >= CONTROL_UI_MAX_REQUESTS_PER_FRAME
                || (!invalid && !image && elapsed_us_since(frame_started) > CONTROL_UI_BUDGET_US)
            {
                self.captures.awaiting.push_back(request);
                continue;
            }
            let result = self.execute_on_ui(app, &request);
            let _ = request.response.try_send(result);
            served += 1;
        }
        // Keep a remaining root capture armed even when this frame has no
        // projection budget. The matching paint refreshes its scene and asks
        // the root's framebuffer again before rendering.
        let root = WireU64::new(0);
        if self.captures.awaiting.iter().any(|request| {
            request.window_id == Some(root)
                && request.prepared.dispatch.needs_screenshot()
                && self.seat.admit(request).is_ok()
        }) && !self.captures.frames.has_image(root)
        {
            self.captures.frames.rearm(root);
        }
        served
    }
    /// A single queue drain still owns admission. Viewport paints only complete
    /// admitted reads against the same count and service-time budget.
    pub fn finish_window_frame(&mut self, app: &mut W, capture: &dyn WindowCapture) {
        let window = presented(app);
        if !self.seat.is_enabled() {
            return;
        }
        // Fresh: this pass's request budget starts here, not at the frame's top.
        let started = instant_now();
        let mut waiting = std::mem::take(&mut self.captures.awaiting);
        while let Some(request) = waiting.pop_front() {
            let matching = request.window_id == Some(window);
            let image = self.captures.frames.has_image(window);
            let ready = !request.prepared.dispatch.needs_screenshot()
                || image
                || instant_now() >= Self::give_up_at(&request);
            let budget = self.captures.served < CONTROL_UI_MAX_REQUESTS_PER_FRAME
                && (image
                    || self
                        .captures
                        .service_us
                        .saturating_add(elapsed_us_since(started))
                        <= CONTROL_UI_BUDGET_US);
            if !matching || !ready || !budget {
                self.captures.awaiting.push_back(request);
                continue;
            }
            let result = self.execute_on_ui(app, &request);
            let _ = request.response.try_send(result);
            self.captures.served += 1;
            #[cfg(feature = "test-support")]
            self.observe_completion_for_test(&request.prepared.envelope.request_id);
        }
        self.captures.service_us = self
            .captures
            .service_us
            .saturating_add(elapsed_us_since(started));
        let needs_image = self.captures.awaiting.iter().any(|request| {
            request.window_id == Some(window)
                && request.prepared.dispatch.needs_screenshot()
                && self.seat.admit(request).is_ok()
        });
        if needs_image && !self.captures.frames.has_image(window) {
            self.request_capture(app, capture, window);
        }
        self.prune_frames();
    }
    fn request_capture(&mut self, app: &W, capture: &dyn WindowCapture, window: WireU64) {
        capture.request_capture(CaptureTarget {
            window,
            scene: &|| app.scene_snapshot(),
            frames: &mut self.captures.frames,
            delivery: &self.captures.rendered_tx,
        });
    }
}

impl CaptureService {
    pub(super) fn harvest_rendered<W: GatewayWindow + ?Sized>(&mut self, app: &mut W) {
        while let Ok(frame) = self.rendered_rx.try_recv() {
            let target = frame.window;
            if self
                .frames
                .accept_generation(target, target, frame.generation, frame.raw)
            {
                toast(app, SCREENSHOT_NOTICE.to_owned());
            }
        }
    }
}

#[cfg(feature = "test-support")]
impl<W: GatewayWindow + ?Sized> ControlAccess<W> {
    pub fn publish_screenshot_for_test(&mut self, app: &mut W, mut raw: RawScreenshot) {
        let window = raw.window_id.unwrap_or_else(|| presented(app));
        let source = raw.source_window_id.unwrap_or(window);
        raw.window_id = Some(window);
        raw.source_window_id = Some(source);
        self.captures.frames.arm(
            window,
            crate::window_capture::PaintedScene {
                scene: app.scene_snapshot(),
                pixels_per_point: raw.pixels_per_point,
            },
        );
        self.accept_screenshot(app, window, source, raw);
    }
}

#[cfg(feature = "test-support")]
impl<W: ?Sized + 'static> ControlAccess<W> {
    pub fn awaiting_screenshot_for_test(&self) -> usize {
        self.captures
            .awaiting
            .iter()
            .filter(|request| request.prepared.dispatch.needs_screenshot())
            .count()
    }

    pub fn screenshot_armed_for_test(&self) -> bool {
        self.captures.frames.any_armed()
    }

    pub fn retained_evidence_for_test(&self) -> usize {
        self.evidence.retained()
    }
}
