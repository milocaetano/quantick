//! Tab and alert views lent by the control-plane port families.

use quantick_shell_runtime::metrics::instant_now;

use crate::shell::EguiShell;

pub(crate) type TabReads<'a> = quantick_control_handlers::tab_views::TabReads<'a, EguiShell>;
pub(crate) type TabsMut<'a> = quantick_control_handlers::tab_views::TabsMut<'a, EguiShell>;

/// The three channels the assistant answers on: its popup, the window's
/// acknowledgement toast, and the attention sound.
pub(crate) struct Alerts<'a> {
    surfaces: &'a mut crate::surfaces::Surfaces,
    audio: &'a mut crate::app::replay_and_history::AlertState,
}

impl<'a> Alerts<'a> {
    /// The view over the window's own roots.
    pub(super) fn new(
        surfaces: &'a mut crate::surfaces::Surfaces,
        audio: &'a mut crate::app::replay_and_history::AlertState,
    ) -> Self {
        Self { surfaces, audio }
    }
}

impl quantick_control_handlers::notify::Attention for Alerts<'_> {
    fn show_popup(&mut self, popup: quantick_control_wire::notify::AgentPopup) {
        self.surfaces
            .update(crate::surfaces::HostIntent::AgentPopup(Box::new(
                quantick_ui_model::agent_popup::Intent::Show(popup),
            )));
    }

    fn show_toast(&mut self, message: String) {
        crate::surfaces::toast::note(&mut self.surfaces.toast, message, instant_now());
    }

    fn sound_alert(&mut self) -> Option<String> {
        self.audio
            .alerts
            .play(&[quantick_strategy::sound::Cue::default()])
            .err()
            .map(ToOwned::to_owned)
    }
}
