//! The harness demo stagers: frame-phase scenarios that stage a state a
//! screenshot needs and no click can reach.
//!
//! Not methods on the app: the frame calls each at its phase with only the
//! owners it stages; the two control hooks, which also run calls, borrow
//! theirs through [`WorkspaceCalls`] beside the `GatewayPort` they name. Each
//! compiles only with its harness family (or under test) — the whole file
//! with any of them — so a default build has no demo stage at all. The
//! gated drawing owner captures its requests at executable startup and chooses geometry and consumption; its adapters
//! below project chosen slot times and invoke normal drawing, canvas and
//! history operations. The venue-history and strategy scenarios are decided
//! by `quantick_ui_model::harness` and only applied here; evidence and
//! annotation are decided by the control host. The frame keeps each existing phase in order, including
//! the history phases between drawing scenarios.
#![cfg(any(
    feature = "control-harness",
    feature = "drawing-harness",
    feature = "scenario-harness",
    test
))]

#[cfg(any(feature = "drawing-harness", feature = "scenario-harness", test))]
use crate::surfaces::drawing_chrome::DrawingChromeExt as _;
#[cfg(any(feature = "drawing-harness", test))]
use crate::toolrail::ToolRailExt as _;

#[cfg(any(feature = "scenario-harness", test))]
use crate::pane;
#[cfg(any(feature = "scenario-harness", test))]
use quantick_ui_model::harness::strategy_demo::{self, DEMO_REGION, Finish};

#[cfg(any(feature = "drawing-harness", feature = "scenario-harness", test))]
use super::workspace_calls::WorkspaceCalls;
#[cfg(any(feature = "drawing-harness", feature = "scenario-harness", test))]
use super::workspace_runtime::WorkspaceRuntime;
#[cfg(any(feature = "drawing-harness", test))]
use crate::pane::ChartPane;
#[cfg(any(feature = "drawing-harness", test))]
use crate::surfaces::drawing_chrome::demo::{
    self, DraftHost, GalleryHost, ProfileFacts, ProfileHost, ProfilePreparation, SeriesFacts,
};
#[cfg(any(feature = "control-harness", test))]
use eframe::egui;
#[cfg(any(feature = "drawing-harness", test))]
use quantick_ui_model::drawing_chrome::scenario::{
    Effect as ScenarioEffect, Intent as ScenarioIntent,
};
#[cfg(any(feature = "drawing-harness", test))]
use quantick_workspace::canvas_layout::CanvasLayout;

/// The `QUANTICK_CONTROL_EVIDENCE` hook: capture one evidence bundle
/// through the very read a connected client calls.
///
/// The value is a comma-separated list of tokens: `all` (or `1`) means
/// every registered scope the configured grant already reaches,
/// `screenshot` asks for the window to be rasterised as well, and
/// anything else is a snapshot scope ID. The manifest is logged, so a
/// scripted validation run reads what the bundle covered — and what it
/// did not — without a client on the socket.
///
/// A capture that asked for an image waits for it: the window is asked to
/// rasterise and the hook takes the next frame, giving up after
/// [`super::control_host::CONTROL_EVIDENCE_HOOK_FRAMES`] rather than hanging a capture run on a
/// surface that never presents.
#[cfg(any(feature = "control-harness", test))]
pub(super) fn apply_control_evidence_hook<D>(desk: &mut D, ctx: &egui::Context)
where
    D: super::GatewayPort,
{
    if !desk
        .workspace_calls()
        .bound()
        .control
        .scenarios
        .has_evidence()
    {
        return;
    }
    // Access is taken *before* the request is, so a frame that finds it
    // borrowed leaves the hook pending rather than dropping it silently.
    let lent = super::control_host::lend_gateway(desk, |access, desk| {
        let control = desk.workspace_calls().bound().control;
        let capture = control
            .prepare_evidence(access)
            .expect("the hook was pending one line above");
        if capture.screenshot_not_granted {
            tracing::warn!(
                target: "quantick::control",
                event_code = "CONTROL_EVIDENCE_HOOK_SCREENSHOT_NOT_GRANTED",
                "QUANTICK_CONTROL_EVIDENCE asked for an image without observe.screenshot; capturing without one");
        }
        if capture.wants_screenshot {
            crate::control::harvest_screenshot(access, desk.as_window(), ctx);
            let reads = super::window_health::WindowReads { ctx, surface: None };
            access.service_screenshot(desk.as_window(), &reads);
        }
        let control = desk.workspace_calls().bound().control;
        let (scopes, wants_screenshot) = match control
            .scenarios
            .finish_evidence(capture, access.has_screenshot())
        {
            super::control_host::EvidenceStep::Waiting => {
                ctx.request_repaint();
                return None;
            }
            super::control_host::EvidenceStep::Capture {
                scopes,
                screenshot,
                image_timed_out,
            } => {
                if image_timed_out {
                    tracing::warn!(
                        target: "quantick::control",
                        event_code = "CONTROL_EVIDENCE_HOOK_GAVE_UP_ON_IMAGE",
                        frames = super::control_host::CONTROL_EVIDENCE_HOOK_FRAMES,
                        "the window never delivered a frame to rasterise; capturing without one");
                }
                (scopes, screenshot)
            }
        };
        Some(access.invoke_local_read(
            desk.as_window(),
            "evidence.capture",
            serde_json::json!({ "scopes": scopes, "screenshot": wants_screenshot }),
        ))
    });
    let Some(Some(outcome)) = lent else {
        return;
    };
    match outcome.map(|manifest| {
        quantick_shell_runtime::control_hosting::launch::EvidenceSummary::from_manifest(&manifest)
    }) {
        Ok(summary) => tracing::info!(
            target: "quantick::control",
            event_code = "CONTROL_EVIDENCE_CAPTURED",
            evidence_id = %summary.evidence_id,
            content_digest = %summary.content_digest,
            encoded_bytes = %summary.encoded_bytes,
            chunk_count = summary.chunk_count,
            captured_scopes = summary.captured_scopes,
            omitted_scopes = summary.omitted_scopes,
            not_captured = summary.not_captured,
            unavailable_fields = summary.unavailable_fields,
            screenshot = summary.screenshot,
            "an evidence bundle was captured through the control plane"
        ),
        Err(error) => tracing::warn!(
            target: "quantick::control",
            event_code = "CONTROL_EVIDENCE_HOOK_REFUSED",
            error_code = %error.code,
            error = %error.message,
            "QUANTICK_CONTROL_EVIDENCE could not capture a bundle"
        ),
    }
}

/// Launch scenarios run the label and notification handlers as a trusted
/// local agent: traced on a replay, never through remote-grant admission.
#[cfg(any(feature = "control-harness", test))]
pub(super) fn apply_control_annotate_hooks<D: super::GatewayPort>(desk: &mut D) {
    let remote = quantick_control_handlers::local_invoke::ActionOrigin::Remote;
    let owners = desk.workspace_calls().bound();
    if owners.control.scenarios.has_annotation() {
        let pane = owners.runtime.active_tab().drawing_pane();
        let slot = pane.slots().saturating_sub(1);
        let anchor = pane
            .slot_open_time(slot)
            .zip(pane.closed_bar(slot).map(|bar| bar.close));
        let anchor = anchor.filter(|_| pane.layout.drawing_scope_ready());
        if let Some(input) = owners.control.scenarios.annotation_at(anchor) {
            desk.run_hook_action("annotate.label.create", input, remote);
        }
    }
    match desk
        .workspace_calls()
        .bound()
        .control
        .scenarios
        .notification()
    {
        Some(super::control_host::NotificationStep::Ready { capability, input }) => {
            desk.run_hook_action(capability, input, remote);
        }
        Some(super::control_host::NotificationStep::Refused { channel }) => tracing::warn!(
            target: "quantick::control",
            event_code = "CONTROL_NOTIFY_HOOK_REFUSED",
            channel = %channel,
            "QUANTICK_CONTROL_NOTIFY names no notification channel"
        ),
        None => {}
    }
}

/// Scripted views, the drawing demos and pending history requests, in
/// the order a launch composes them: the frame lends the owners once, and
/// each stage takes only the ones it acts on.
#[cfg(any(feature = "scenario-harness", feature = "drawing-harness", test))]
pub(super) fn apply_scenario_hooks(owners: WorkspaceCalls<'_>) {
    #[cfg(any(feature = "scenario-harness", test))]
    owners
        .chrome
        .harness
        .apply_scripted_view(&mut owners.runtime.tabs);
    #[cfg(any(feature = "drawing-harness", test))]
    apply_drawing_demo(owners.runtime, owners.surfaces);
    #[cfg(any(feature = "scenario-harness", test))]
    owners
        .chrome
        .harness
        .apply_load_older(&mut owners.runtime.tabs, owners.config);
    #[cfg(any(feature = "scenario-harness", test))]
    owners
        .chrome
        .harness
        .apply_load_older_candles(&mut owners.runtime.tabs, owners.config);
    #[cfg(any(feature = "drawing-harness", test))]
    apply_drawing_draft(owners.runtime, owners.surfaces);
    #[cfg(any(feature = "scenario-harness", test))]
    apply_venue_history_demo(&mut owners.chrome.harness, owners.runtime);
    #[cfg(any(feature = "drawing-harness", test))]
    apply_frvp_demo(owners.runtime, owners.surfaces);
    #[cfg(any(feature = "drawing-harness", test))]
    apply_avwap_demo(owners.runtime, owners.surfaces);
    #[cfg(any(feature = "scenario-harness", test))]
    apply_strategy_demo(
        owners.runtime,
        owners.surfaces,
        &mut owners.chrome.harness,
        &mut *owners.audio.alerts,
    );
    #[cfg(any(feature = "scenario-harness", test))]
    owners
        .chrome
        .harness
        .apply_replay_restart(&mut owners.runtime.tabs, owners.config);
}

/// The `QUANTICK_VENUE_HISTORY_DEMO` hook: a venue candle prefix in front
/// of the bars cut from prints, delivered through the very path a feed's
/// reply takes, so what is photographed is the real seam and the real
/// loading state rather than a picture of them.
#[cfg(any(feature = "scenario-harness", test))]
pub(super) fn apply_venue_history_demo(
    harness: &mut crate::harness::Harness,
    runtime: &mut WorkspaceRuntime,
) {
    let bars = runtime.active_tab().flow_pane.series.state.bars().len();
    let Some((candles, slice)) = harness
        .venue_history_demo()
        .and_then(|demo| demo.stage(bars))
    else {
        return;
    };
    harness.venue_history_demo_staged();
    deliver_synthetic_prefix(runtime, candles, slice);
}

/// Deliver `candles` of [`quantick_ui_model::harness::demo::synthetic_prefix`]
/// before the first engine bar. Returns whether the candles were delivered: without a bar to sit them
/// in front of there is no seam to anchor on, and a caller that promised a
/// long history in its caption had better wait rather than photograph a
/// short one.
#[cfg(any(feature = "drawing-harness", feature = "scenario-harness", test))]
pub(super) fn deliver_synthetic_prefix(
    runtime: &mut WorkspaceRuntime,
    candles: i64,
    slice: quantick_sources::ohlcv::OhlcvSlice,
) -> bool {
    let tab_id = runtime.tabs.active_id();
    let tab = runtime.active_tab_mut();
    let Some(first) = tab.flow_pane.series.state.bars().first() else {
        return false;
    };
    let interval = quantick_sources::ohlcv::OHLCV_BASE_INTERVAL_MS;
    let bars =
        quantick_ui_model::harness::demo::synthetic_prefix(first.open_time, first.open, candles);
    tab.deliver_ohlcv_slice(tab_id, interval, bars, slice);
    true
}

/// The `QUANTICK_STRATEGY_DEMO` hook: a named rectangle over the recent
/// tape with a force-bar instance armed on it (`1`), the arming dialog
/// open over it (`popup`), that dialog with the **alarm section
/// unfolded** (`alarm`), or an **alarm-only** instance wearing a
/// standing preview mark (`alarm-badge`). The rectangle spans the
/// visible middle of the chart so `QUANTICK_CONTEXT_MENU=chart`'s centre
/// click lands on it and opens the per-drawing menu. Consumed once the
/// chart has bars enough, like the drawings demo.
#[cfg(any(feature = "scenario-harness", test))]
pub(super) fn apply_strategy_demo(
    runtime: &mut WorkspaceRuntime,
    surfaces: &mut crate::surfaces::Surfaces,
    harness: &mut crate::harness::Harness,
    alerts: &mut dyn quantick_alerts::delivery::AlertSink,
) {
    let Some(mode) = harness.strategy_demo() else {
        return;
    };
    let pane = &mut runtime.active_tab_mut().flow_pane;
    let closed = pane.closed_slots();
    let newest = closed.checked_sub(1).and_then(|slot| pane.closed_bar(slot));
    let close = newest.and_then(|bar| rust_decimal::prelude::ToPrimitive::to_f64(&bar.close));
    let Some(plan) = strategy_demo::plan(mode, closed, close) else {
        return;
    };
    let Some(rectangle) = quantick_drawings::DRAWING_TOOLS
        .into_iter()
        .find(|tool| tool.id() == quantick_drawings::RECTANGLE_TOOL_ID)
    else {
        // No rectangle in the registry: staging can never succeed, so
        // the flag is consumed rather than retried forever.
        harness.strategy_demo_staged();
        return;
    };
    for point in plan.points(|slot| pane.slot_open_time(slot)) {
        pane.drawings.place_with(
            rectangle,
            &quantick_drawings::DrawingBand::Price,
            point,
            |tool| {
                quantick_drawings::NewDrawing::explicit(Default::default(), tool.default_payload())
            },
        );
    }
    let index = pane.drawings.items().len().saturating_sub(1);
    pane.drawings.rename_at(index, DEMO_REGION);
    let drawing_id = pane.drawings.items()[index].id;
    // Staged: the rectangle exists, so the hook is consumed.
    harness.strategy_demo_staged();
    if let Some(name) = plan.armed_as {
        let index = runtime.tabs.active_index();
        let _ = runtime.tabs.runtime_mut(index).arm_strategy_instance(
            alerts,
            pane::PaneSide::Flow,
            drawing_id,
            &plan.form,
            name.to_owned(),
        );
    }
    let (pane, strategies) = runtime
        .active_tab_mut()
        .pane_with_strategies(pane::PaneSide::Flow);
    let drawing = pane.drawings.index_of(drawing_id);
    match plan.finish {
        Finish::Armed => {}
        Finish::PreviewBadge => {
            if let Some(instance) = strategies.anchors.for_drawing_mut(drawing_id) {
                instance.mark = quantick_strategy::anchors::AlarmMark::Preview;
            }
        }
        Finish::EndAt { behind_bar } => {
            if let Some(index) = drawing {
                for point in &mut pane.drawings.items_mut()[index].points {
                    point.bar = point.bar.min(behind_bar);
                }
            }
        }
        Finish::OffSeries => {
            if let Some(index) = drawing {
                pane.drawings.items_mut()[index].off_series = true;
            }
        }
        Finish::Popup { sound_picker } => {
            let popup = &mut surfaces.strategy_popup;
            if sound_picker {
                popup.update(quantick_ui_model::strategy_popup::Intent::StageSoundPicker);
            }
            popup.update(quantick_ui_model::strategy_popup::Intent::Open {
                tab: runtime.tabs.active_id(),
                side: pane::PaneSide::Flow,
                drawing: drawing_id,
                form: Box::new(plan.form),
            });
        }
    }
    if !matches!(plan.finish, Finish::Armed | Finish::Popup { .. }) {
        // Placing a drawing selects it, and a selected drawing raises the
        // context bar across its own top edge, which is where the badge
        // this scene exists to photograph sits.
        let pane = runtime.active_tab_mut().pane_mut(pane::PaneSide::Flow);
        pane.drawings.select(None);
    }
    // This demo places its rectangle, which selects it, which closes a
    // panel the launch may have asked for: keep a
    // `QUANTICK_DRAWING_INSPECTOR=1` request alive across it, as every
    // placing demo does.
    surfaces.drawing_chrome.carry_across_selection();
}

#[cfg(any(feature = "drawing-harness", test))]
fn facts(pane: &ChartPane) -> SeriesFacts {
    SeriesFacts {
        slots: pane.slots(),
        last_close: close(pane, pane.slots().saturating_sub(1)),
        auto_range: pane.frame.auto_range,
    }
}
#[cfg(any(feature = "drawing-harness", test))]
fn close(pane: &ChartPane, slot: usize) -> Option<f64> {
    pane.closed_bar(slot)
        .and_then(|bar| rust_decimal::prelude::ToPrimitive::to_f64(&bar.close))
}
#[cfg(any(feature = "drawing-harness", test))]
pub(super) fn apply_drawing_demo(
    runtime: &mut WorkspaceRuntime,
    surfaces: &mut crate::surfaces::Surfaces,
) {
    let chrome = &mut surfaces.drawing_chrome;
    if !chrome.demos().gallery_requested() {
        return;
    }
    let slots = runtime.active_tab().flow_pane.slots();
    let tools = quantick_drawings::DRAWING_TOOLS;
    if !chrome.demos().gallery_ready(slots, tools.len()) {
        return;
    }

    let pane = &runtime.active_tab().flow_pane;
    let series = facts(pane);
    let samples = chrome
        .demos()
        .gallery_sample_slot(slots)
        .map_or_else(Vec::new, |slot| {
            crate::bands::samples_at(&pane.indicators, slot)
        });
    let Some(ScenarioEffect::Gallery(mut plan)) = chrome.scenario(ScenarioIntent::GalleryReady {
        series,
        tools: tools.to_vec(),
        samples,
    }) else {
        return;
    };
    if plan.shared == Some(true) {
        runtime
            .active_tab_mut()
            .set_layout(CanvasLayout::TimeAndFlow);
    }
    let pane = &mut runtime.active_tab_mut().flow_pane;
    plan.project_times(|slot| pane.slot_open_time(slot));
    let center = plan.apply_main(&mut pane.drawings, |intent| chrome.scenario(intent));
    if let (Some(center), Some(chart)) = (center, pane.frame.chart_area) {
        pane.model
            .viewport
            .center_on_bar(center, chart.width(), slots);
    }
    plan.apply_bands(&mut pane.drawings);
    chrome.carry_across_selection();
    // Recut follows taking the ready gallery, even if placement made no object.
    if chrome.demos().recut_requested() {
        let tab = runtime.active_tab_mut();
        let pane = &mut tab.flow_pane;
        let first = pane.slot_open_time(0);
        let base = close(pane, 0);
        demo::apply_recut_marker(&mut pane.drawings, first, base);
        let spec = *pane.spec.retained(crate::state::BarKind::Tick);
        let value = demo::demo_recut_count(spec.parameter());
        pane.spec
            .retain(spec.with_parameter("count", value).expect("positive count"));
        tab.apply_spec_changes();
        tab.apply_spec_changes();
    }
}
#[cfg(any(feature = "drawing-harness", test))]
pub(super) fn apply_drawing_draft(
    runtime: &mut WorkspaceRuntime,
    surfaces: &mut crate::surfaces::Surfaces,
) {
    if surfaces.drawing_chrome.demos().draft_requested().is_none() {
        return;
    }
    let pane = &runtime.active_tab().flow_pane;
    let (chart, facts) = (pane.frame.chart_area, facts(pane));
    let Some(ScenarioEffect::Draft(mut plan)) =
        surfaces
            .drawing_chrome
            .scenario(ScenarioIntent::DraftReady {
                tool: surfaces.toolrail.tool().drawing_tool(),
                chart_available: chart.is_some(),
                series: facts,
            })
    else {
        return;
    };
    let pane = &mut runtime.active_tab_mut().flow_pane;
    plan.project_times(|slot| pane.slot_open_time(slot));
    plan.apply(&mut pane.drawings);
    pane.gestures.parked_hand = Some(plan.hand(crate::scene_painter::EguiRect::egui(
        chart.expect("model requires chart"),
    )));
}
#[cfg(any(feature = "drawing-harness", test))]
pub(super) fn apply_frvp_demo(
    runtime: &mut WorkspaceRuntime,
    surfaces: &mut crate::surfaces::Surfaces,
) {
    let chrome = &mut surfaces.drawing_chrome;
    let Some(request) = chrome.demos().profile_requested() else {
        return;
    };
    let index = usize::from(request.stress);
    // Optional access proves the target exists; pane_mut's fallback cannot.
    let slots = runtime.active_tab().pane_at(index).map(|pane| pane.slots());
    let tool = quantick_drawings::DRAWING_TOOLS
        .into_iter()
        .find(|tool| tool.id() == quantick_drawings::frvp::TOOL_ID);
    match chrome.scenario(ScenarioIntent::PrepareProfile {
        slots,
        tool_available: tool.is_some(),
    }) {
        Some(ScenarioEffect::ProfilePreparation(ProfilePreparation::Ready)) => {}
        Some(ScenarioEffect::ProfilePreparation(ProfilePreparation::Prefix { candles })) => {
            let complete = quantick_sources::ohlcv::OhlcvSlice::Last { complete: true };
            if !deliver_synthetic_prefix(runtime, candles, complete) {
                return;
            }
        }
        _ => return,
    }
    // The same actual pane survives delivery. Fresh slots include its prefix.
    let Some(pane) = runtime.active_tab_mut().pane_at_mut(index) else {
        return;
    };
    let facts = ProfileFacts {
        slots: pane.slots(),
        prefix: pane.series.history_prefix.len(),
    };
    let Some(ScenarioEffect::Profile(geometry)) =
        chrome.scenario(ScenarioIntent::ProfileReady(facts))
    else {
        return;
    };
    let price = close(pane, geometry.close_slot);
    let mut plan = geometry.plan(
        tool.expect("profile tool checked before history delivery"),
        price,
    );
    plan.project_times(|slot| pane.slot_open_time(slot));
    plan.apply(&mut pane.drawings);
    if plan.carries_inspector() {
        chrome.carry_across_selection();
    }
}
#[cfg(any(feature = "drawing-harness", test))]
pub(super) fn apply_avwap_demo(
    runtime: &mut WorkspaceRuntime,
    surfaces: &mut crate::surfaces::Surfaces,
) {
    let chrome = &mut surfaces.drawing_chrome;
    if !chrome.demos().avwap_requested() {
        return;
    }
    let slots = runtime.active_tab().flow_pane.slots();
    let effect = chrome.scenario(ScenarioIntent::AvwapReady { slots });
    let Some((geometry, tool)) = demo::resolve_avwap(effect, || {
        quantick_drawings::DRAWING_TOOLS
            .into_iter()
            .find(|tool| tool.id() == quantick_drawings::avwap::TOOL_ID)
    }) else {
        return;
    };
    let pane = &mut runtime.active_tab_mut().flow_pane;
    let price = close(pane, geometry.slot);
    let mut plan = geometry.plan(tool, price);
    plan.project_times(|slot| pane.slot_open_time(slot));
    plan.apply(&mut pane.drawings);
    chrome.carry_across_selection();
}
