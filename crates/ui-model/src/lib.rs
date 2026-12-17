//! Intent-driven UI state. Domain decisions remain in their owning crates.
//! Time, snapshots and completion results arrive as intents; no clock is read.

pub mod canvas_capabilities;
pub mod canvas_chrome_scene;
pub mod canvas_guides;
mod catalog;
pub mod cell_menu;
pub mod colour_palette;
pub mod command;
pub mod discipline;
pub mod error;
pub mod frame_settlement;
#[cfg(any(feature = "scenario-harness", feature = "drawing-harness", test))]
#[allow(
    clippy::expect_used,
    reason = "dev-only scenario harness: a missing fixture fails the scenario"
)]
pub mod harness;
pub mod indicator_layout;
pub mod indicator_manager;
mod invariant;
pub mod late_effects;
#[cfg(any(feature = "scenario-harness", test))]
pub mod launch_scenario;
pub mod layout_ops;
pub mod layout_picker;
pub mod live_desk;
pub mod manage_workspaces;
pub mod menu_close;
pub mod pane;
pub mod pane_menu;
pub mod pane_menu_apply;
pub mod pane_menu_scene;
pub mod pane_strategies;
pub mod paper_report;
pub mod plugins;
#[cfg(test)]
#[path = "scratch_tests.rs"]
mod scratch;
pub mod script_editor_host;
pub mod script_reload;
pub mod store_home;
pub mod strategy_describe_contract;
pub mod strategy_desk;
pub mod tab_layout;
pub mod tab_lifetime;
pub mod tab_record;
#[cfg(any(test, feature = "test-support"))]
pub mod testkit;
pub mod wheel;
pub mod window_geometry;
#[cfg(test)]
mod windows_tests;
pub mod workspace_menu;
pub mod workspace_menu_scene;

/// A surface's act that is a registered capability, in its owner's words.
/// The host turns it into its capability's input, runs it as the trader's
/// hand through the door an agent's call takes, and hands the answer back to
/// the surface that asked. A new [`quantick_alerts::AlertCommand`] variant
/// needs no host arm; a new kind of hand call needs its own arm in the
/// host's dispatch (`ui-egui`'s `frame_calls::hand_calls`).
#[derive(Debug, Clone, PartialEq)]
pub enum HandCall {
    /// An alert definition change; its answer settles the alert editor.
    Alert(Box<quantick_alerts::AlertCommand>),
}

/// A deterministic transition over cached presentation state.
pub trait Model {
    type State;
    type Intent;
    type Effects;
    fn update(state: &mut Self::State, intent: Self::Intent) -> Self::Effects;
}

/// A local host operation returns residual effects and at most one terminal receipt.
pub type LocalEffects<'a, M> =
    dyn FnMut(<M as Model>::Effects) -> (<M as Model>::Effects, Option<<M as Model>::Intent>) + 'a;

/// A bounded input/paint transaction over the adapter's actual state.
/// Views can emit an intent and borrow the updated projection before painting
/// dependent widgets. Effects are delivered immediately and exactly once.
pub struct UpdateSession<'a, M: Model> {
    state: &'a mut M::State,
    sink: &'a mut dyn FnMut(M::Effects),
    local: Option<&'a mut LocalEffects<'a, M>>,
}
impl<M: Model> UpdateSession<'_, M> {
    /// Reborrow a bounded transaction for a view helper without exposing mutable state.
    pub fn reborrow(&mut self) -> UpdateSession<'_, M> {
        UpdateSession {
            state: self.state,
            sink: self.sink,
            local: self
                .local
                .as_mut()
                .map(|handler| &mut **handler as &mut LocalEffects<'_, M>),
        }
    }
    pub fn state(&self) -> &M::State {
        self.state
    }
    pub fn update(&mut self, intent: M::Intent) {
        let effects = M::update(self.state, intent);
        let (effects, receipt) = match self.local.as_mut() {
            Some(handler) => handler(effects),
            None => (effects, None),
        };
        (self.sink)(effects);
        // A receipt updates the projection synchronously, but does not re-enter
        // local execution. It must be terminal rather than another IO request.
        if let Some(receipt) = receipt {
            (self.sink)(M::update(self.state, receipt));
        }
    }
    /// Install a local host handler for this paint transaction only. Nested
    /// installation is unsupported; ordinary reborrow preserves the handler.
    /// A returned receipt is terminal: its effects use the original sink and
    /// never re-enter this handler. The receipt settles before update returns.
    pub fn with_local_effects<R>(
        &mut self,
        handler: &mut LocalEffects<'_, M>,
        paint: impl FnOnce(&mut UpdateSession<'_, M>) -> R,
    ) -> R {
        assert!(
            self.local.is_none(),
            "local effect handlers cannot be nested"
        );
        paint(&mut UpdateSession {
            state: self.state,
            sink: self.sink,
            local: Some(handler),
        })
    }
}

/// Scoped model storage shared by every host. `V` contains host-only mechanics;
/// this crate never paints it or gives it authority over a domain owner.
pub struct Adapter<M: Model, V, E> {
    pub model_state: M::State,
    pub view: V,
    effects: fn(M::Effects) -> E,
    slots: &'static [Slot],
    scopes: std::collections::BTreeMap<u64, (M::State, V)>,
}
impl<M: Model, V, E> Adapter<M, V, E> {
    pub fn new(view: V, effects: fn(M::Effects) -> E) -> Self
    where
        M::State: Default,
    {
        Self {
            model_state: Default::default(),
            view,
            effects,
            slots: &[],
            scopes: Default::default(),
        }
    }
    /// Bind the existing frame locations declared by this adapter's catalog row.
    pub fn in_slots(mut self, slots: &'static [Slot]) -> Self {
        self.slots = slots;
        self
    }
    pub fn supports_pass(&self, slot: Slot) -> bool {
        self.slots.contains(&slot)
    }
    /// Borrow host-specific facts for one declared pass without storing or
    /// cloning them. Every pass updates the same state and delivers each effect once.
    pub fn with_pass<R>(
        &mut self,
        slot: Slot,
        sink: impl FnMut(E),
        paint: impl FnOnce(&mut V, &mut UpdateSession<'_, M>) -> R,
    ) -> Option<R> {
        self.supports_pass(slot)
            .then(|| self.with_updates(sink, paint))
    }
    pub fn update(&mut self, intent: M::Intent) -> E {
        (self.effects)(M::update(&mut self.model_state, intent))
    }
    pub fn with_updates<R>(
        &mut self,
        mut sink: impl FnMut(E),
        paint: impl FnOnce(&mut V, &mut UpdateSession<'_, M>) -> R,
    ) -> R {
        let convert = self.effects;
        let mut forward = |effects| sink(convert(effects));
        paint(
            &mut self.view,
            &mut UpdateSession {
                state: &mut self.model_state,
                sink: &mut forward,
                local: None,
            },
        )
    }
    pub fn retain_scopes(&mut self, keep: impl Fn(u64) -> bool) {
        self.scopes.retain(|scope, _| keep(*scope));
    }
}
impl<M: Model, V: Default, E> Adapter<M, V, E>
where
    M::State: Default,
{
    pub fn scoped(&mut self, scope: u64) -> (&mut M::State, &mut V) {
        let (state, view) = self.scopes.entry(scope).or_default();
        (state, view)
    }
    pub fn with_scoped_updates<R>(
        &mut self,
        scope: u64,
        mut sink: impl FnMut(E),
        paint: impl FnOnce(&mut V, &mut UpdateSession<'_, M>) -> R,
    ) -> R {
        let convert = self.effects;
        let (state, view) = self.scoped(scope);
        let mut forward = |effects| sink(convert(effects));
        paint(
            view,
            &mut UpdateSession {
                state,
                sink: &mut forward,
                local: None,
            },
        )
    }
    pub fn update_scoped(&mut self, scope: u64, intent: M::Intent) -> E {
        let effects = self.effects;
        let (state, _) = self.scoped(scope);
        effects(M::update(state, intent))
    }
}

/// Existing frame locations available to catalog entries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    /// Leading subpass of the existing overlay stage; takes precedence over Overlay.
    LeadingOverlay,
    Overlay,
    HomeCanvas,
    PaneHeader,
    TitleBar,
    Toolbar,
    MenuBar,
    MenuDialogs,
    /// The Settings window, on the window it opened on.
    Settings,
    EditorDialogs,
    TabStrip,
    StatusLine,
    PinnedInspector,
    DrawingChrome,
    EarlyEdgePanels,
    EdgePanels,
    LateEdgePanels,
    FrameTailPaperPanels,
}

macro_rules! models {
    (modules { $($modules:tt)* }
     models { $( [$($model_attr:meta),*] [$($view_attr:meta),*]
        $field:ident: $tag:ident => $model:ident = $model_file:literal, $view:ident = $view_file:literal,
        $effects:path, $slot:ident $(| $additional_slot:ident)*, $dispatch:ident; )* }) => {
        $($(#[$model_attr])* #[path = $model_file] pub mod $model;)*
        /// Typed host effects can grow when a new catalog row docks.
        #[non_exhaustive]
        #[derive(Debug, PartialEq)]
        pub enum HostEffect {
            $($(#[$model_attr])* $tag(<$model::Model as Model>::Effects),)*
            /// What the dock's borrowed paper pass asked for while painting;
            /// dock intents themselves ask the host nothing.
            PaperPanel(dock::PaperPanelEffects),
        }


    };
}
surface_catalog!(models);

#[cfg(test)]
#[path = "lib_inline_tests.rs"]
mod lib_inline_tests;

#[cfg(test)]
pub mod chrome;

#[cfg(test)]
mod local_effects_tests;
