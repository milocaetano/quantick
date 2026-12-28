//! The harness port's egui edge — where an agent's grip on the window docks.
//!
//! What every window hook *means* — its parse, its one-shot and its frame
//! budget — is owned headlessly by [`quantick_ui_model::harness::HookValues`];
//! read that module first. [`Harness`] wraps it with the only part that
//! needs egui: the scripted presses and releases pushed into a frame's
//! `RawInput`, and the stress run's scripted hand. The trunk holds one
//! [`Harness`] and asks it through the owner's named methods (reached by
//! `Deref`), never its fields.
//!
//! The whole module compiles only with `harness` (or under test): a
//! default build has no harness, no hook value and no scripted frame stage.

#![cfg(any(feature = "harness", test))]

use eframe::egui;
use quantick_feed::hooks::CapturedInputs as ScenarioInputs;
use quantick_ui_model::harness::HookValues;

/// Every window hook value, plus the egui input state their scripted clicks
/// carry between frames.
///
/// `Default` is gated to test builds for the reason
/// [`HookValues`] states: the trunk has exactly one way to build a harness.
#[cfg_attr(test, derive(Default))]
pub(crate) struct Harness {
    values: HookValues,
    /// The scripted right-click's matching release, on the frame after it.
    context_menu_release: Option<egui::Pos2>,
    /// The chart-layer submenu press's matching release, on the following frame.
    context_menu_layers_release: Option<egui::Pos2>,
    /// Where the scripted menu's button last was, and for how many frames.
    menu_button_held: (egui::Pos2, u32),
    /// The scripted menu press's matching release, on the frame after it.
    menu_release: Option<egui::Pos2>,
    /// `QUANTICK_STRESS_INPUT`: the stress run's scripted hand, if armed.
    pub(crate) stress_input: Option<crate::stress_input::StressInput>,
}

impl std::ops::Deref for Harness {
    type Target = HookValues;

    fn deref(&self) -> &HookValues {
        &self.values
    }
}

impl std::ops::DerefMut for Harness {
    fn deref_mut(&mut self) -> &mut HookValues {
        &mut self.values
    }
}

impl Harness {
    /// Parse every window hook once, from the inputs the composition root
    /// captured at launch.
    pub(crate) fn capture(env: &ScenarioInputs) -> Self {
        Self {
            values: HookValues::capture(env),
            context_menu_release: None,
            context_menu_layers_release: None,
            menu_button_held: (egui::Pos2::ZERO, 0),
            menu_release: None,
            stress_input: env
                .var("QUANTICK_STRESS_INPUT")
                .and_then(|value| crate::stress_input::StressInput::from_env_value(&value)),
        }
    }

    /// The press went out: disarm the pane and hold its release until the
    /// frame that lets the button up.
    pub(crate) fn context_menu_pressed(&mut self, position: egui::Pos2) {
        self.values.context_menu_pressed();
        self.context_menu_release = Some(position);
    }

    /// Release the scripted right-click, then deliver the click that expands
    /// `chart layers` through its painted button. Returns whether this frame's
    /// input belongs to either follow-up.
    pub(crate) fn push_context_menu_followup(
        &mut self,
        raw_input: &mut egui::RawInput,
        position: Option<egui::Pos2>,
    ) -> bool {
        let (position, button, pressed) = if let Some(position) = self.context_menu_release.take() {
            (position, egui::PointerButton::Secondary, false)
        } else if let Some(position) = self.context_menu_layers_release.take() {
            (position, egui::PointerButton::Primary, false)
        } else if self.values.context_menu_layers_owed() {
            let Some(position) = position else {
                return false;
            };
            self.values.context_menu_layers_pressed();
            self.context_menu_layers_release = Some(position);
            raw_input.events.push(egui::Event::PointerMoved(position));
            (position, egui::PointerButton::Primary, true)
        } else {
            return false;
        };
        raw_input.events.push(egui::Event::PointerButton {
            pos: position,
            button,
            pressed,
            modifiers: egui::Modifiers::default(),
        });
        true
    }

    /// Whether the button held still long enough to press: the `⋮` rides the right
    /// edge, and the window takes its scripted size a few frames in.
    fn menu_button_settled(&mut self, position: egui::Pos2) -> bool {
        const SETTLED_FRAMES: u32 = 10;
        let (held, frames) = self.menu_button_held;
        let frames = if held == position { frames + 1 } else { 0 };
        self.menu_button_held = (position, frames);
        frames >= SETTLED_FRAMES
    }

    /// Send each press and release through egui, waiting for the painted target.
    ///
    /// `window` is the `⋮` button, which must also hold still before it is
    /// pressed; every later step of a path is a row its own draw published.
    pub(crate) fn push_menu_input(
        &mut self,
        ctx: &egui::Context,
        raw_input: &mut egui::RawInput,
        window: Option<egui::Rect>,
        history: Option<egui::Rect>,
    ) -> bool {
        let click = if let Some(position) = self.menu_release.take() {
            Some((position, false))
        } else if let Some(menu) = self.values.scripted_menu_ready() {
            let rect = match menu.target() {
                "Window" => window.filter(|rect| self.menu_button_settled(rect.center())),
                "History" => history,
                target => {
                    let id = egui::Id::unique(("scripted_menu", target));
                    ctx.data_mut(|data| data.remove_temp::<Option<egui::Rect>>(id).flatten())
                }
            };
            rect.map(|rect| {
                let position = rect.center();
                tracing::info!(
                    event_code = "SCRIPTED_MENU_PRESS",
                    target = menu.target(),
                    ?position
                );
                self.values.scripted_menu_pressed(menu);
                self.menu_release = Some(position);
                (position, true)
            })
        } else {
            None
        };
        if let Some((position, pressed)) = click {
            raw_input.events.push(egui::Event::PointerMoved(position));
            raw_input.events.push(egui::Event::PointerButton {
                pos: position,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::default(),
            });
            return true;
        }
        false
    }
}

quantick_feed::hooks::declare_hooks![
    /// `=<ms>`: a stress run's **scripted hand**: a pan, a wheel notch or a time-axis double click
    /// per period, as real pointer events. Logs `STRESS_INPUT_SUMMARY`;
    /// `tools/stress/replay_stress.py` grades it
    "QUANTICK_STRESS_INPUT"
];
