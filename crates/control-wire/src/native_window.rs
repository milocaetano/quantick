//! Explicit native window requests; no market or worker state is changed.
use quantick_control::registry::IdempotencyPolicy;
use quantick_control_host::authority::{LAYOUT_MODULE_ID, LAYOUT_PERMISSIONS, Posture, TRANSIENT};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

const RESULT_MAX_BYTES: usize = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WindowState {
    Normal,
    Maximized,
    Minimized,
}

crate::define_capability! {
    pub const WINDOW_STATE_CAPABILITY_ID: &str = "layout.window.state.set";
    input: struct WindowInput {
        pub state: WindowState,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub window_id: Option<quantick_control::wire::WireU64>,
    },
    result: struct WindowResult {
        /// Accepted for the next native frame; this is not an OS acknowledgement.
        pub requested: WindowState,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub window_id: Option<quantick_control::wire::WireU64>,
    },
    spec: WINDOW_STATE = {
        module: LAYOUT_MODULE_ID,
        title: "Set native window state",
        description: "Requests normal, maximized or minimized presentation state for window_id, or the focused live market window when omitted. The result is acceptance, not an OS acknowledgement; workspace.windows reports observed state. Application exit is excluded from agent authority.",
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: Some(
            "Explicit states never toggle. A required idempotency key replays the accepted request without minimizing twice.",
        ),
        posture: Posture {
            idempotency: IdempotencyPolicy::Required,
            cost: RESULT_MAX_BYTES,
            ..TRANSIENT
        },
    },
    readbacks: [
        // Scene selection reports OS-observed presentation, independently of acceptance.
        crate::readback::snapshot(
            WINDOW_STATE_CAPABILITY_ID,
            IdempotencyPolicy::Required,
            crate::scene::CONTROLS_SCOPE_ID,
            "controls[].selected",
            "Read scene.read with window_id from the accepted result. tab_strip.maximize or tab_strip.minimize is selected once that native viewport reports its state; both clear in normal state",
            &["native_window_requests_validate_authority_and_retry_without_repeating_the_effect"],
        ),
    ],
    documents: [
        ("native-window-input-v1.schema.json", WindowInput),
        ("native-window-result-v1.schema.json", WindowResult),
    ],
}

impl Copy for WindowInput {}
impl Copy for WindowResult {}

/// One bounded native request waits for the UI thread to deliver it.
#[derive(Default)]
pub struct WindowRequests {
    pending: Option<WindowState>,
}
impl WindowRequests {
    pub fn request(
        &mut self,
        state: WindowState,
    ) -> Result<(), quantick_control::error::ControlError> {
        if self.pending.is_some_and(|pending| pending != state) {
            return Err(quantick_control::error::ControlError::invalid_request(
                "a native window request is already pending",
            ));
        }
        self.pending = Some(state);
        Ok(())
    }
    pub fn take(&mut self) -> Option<WindowState> {
        self.pending.take()
    }
}

#[cfg(test)]
#[path = "native_window_tests.rs"]
mod native_window_tests;
