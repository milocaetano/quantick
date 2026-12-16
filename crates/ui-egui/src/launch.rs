//! The composition root's inputs: every `QUANTICK_*` a default build reads.
//!
//! `main` calls [`LaunchConfig::capture`] once, before any thread, window or
//! owner exists, and nothing else in a default build reads a `QUANTICK_*` from
//! the process environment. What it captures is operator configuration a
//! trader is told about in `README.md` and `docs/`: the config file, the
//! opening market, the log format, the Binance book depth, and the folders for
//! replays, deal recordings, indicator scripts, the paper journal and the
//! bubble presets. Each is handed down typed — `main` passes the config path,
//! the selection and the log format; the folders are [`install`]ed once for the
//! stores that resolve them; the book depth goes to the feed crate. The
//! parsing is the headless document [`LaunchEnv`]; this file declares its
//! names and owns the process-wide install and the native window.
//!
//! Capture, demo, automation and fault hooks are not configuration and are not
//! here. They compile only under the `harness` Cargo features or `cfg(test)`
//! (see `crate::hooks`), so a default binary names none of them; a harness
//! build's `main` captures them too, so no owner reads the environment. The window
//! hooks in `window` are the one pair captured beside the configuration, and
//! they are gated the same way.

use std::ffi::OsString;

use quantick_stores::launch_env::{LaunchEnv, OperatorPaths, restore_size};

// Gated inside the file (`#![cfg]`): the window hooks are harness.
pub(super) mod boot;
pub(crate) mod window;

/// The commit this binary was built from, when the build said so. Build
/// metadata read at compile time; setting the variable at runtime does nothing.
pub(crate) const GIT_COMMIT: Option<&str> = option_env!("QUANTICK_GIT_COMMIT");

/// Everything the executable reads before it builds anything: the operator
/// configuration document, and in a harness build the window hooks.
#[derive(Default)]
pub(crate) struct LaunchConfig {
    pub env: LaunchEnv,
    #[cfg(any(feature = "scenario-harness", test))]
    pub window: window::WindowHooks,
}

impl LaunchConfig {
    /// Read every launch input, once, through `lookup`.
    pub fn capture(mut lookup: impl FnMut(&str) -> Option<OsString>) -> Self {
        Self {
            env: LaunchEnv::capture(&mut lookup),
            #[cfg(any(feature = "scenario-harness", test))]
            window: window::WindowHooks::capture(&mut lookup),
        }
    }

    /// The native window this run opens: the saved size (see
    /// [`Self::window_size`]), the title and the bundled icon.
    pub fn native_options(&self, saved: Option<[f32; 2]>) -> eframe::NativeOptions {
        let mut viewport = eframe::egui::ViewportBuilder::default()
            .with_inner_size(self.window_size(saved))
            .with_title("quantick")
            .with_decorations(false);
        match eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")) {
            Ok(icon) => viewport = viewport.with_icon(icon),
            Err(error) => {
                tracing::warn!(target: "quantick::app", schema_version = 1_u8, event_code = "WINDOW_ICON_INVALID", %error, action = "open_without_icon", "the bundled window icon is not a valid PNG");
            }
        }
        eframe::NativeOptions {
            // No `with_min_inner_size`: the window has no floor. Below roughly
            // 900x560 the chrome stops collapsing and starts clipping — the
            // drawing rail falls past its Minimal stage — but that is a layout that
            // reads badly, not one that breaks, and a trader parking the chart
            // in a sliver beside another window is a real thing to want. The
            // one place a floor is still kept is what the app *reopens* at;
            // see `quantick_stores::launch_env::REOPEN_FLOOR_PX`.
            viewport,
            ..Default::default()
        }
    }

    /// The size the window opens at: the saved one, floored; or, in a build
    /// with the scenario harness, the size a validation run asked for.
    pub fn window_size(&self, saved: Option<[f32; 2]>) -> [f32; 2] {
        #[cfg(any(feature = "scenario-harness", test))]
        if let Some(size) = self.window.requested_size() {
            return size;
        }
        restore_size(saved)
    }
}

/// Why this session must write no store: `Some` when the environment's
/// variable names (`environment`) include a `QUANTICK_*` not `registered`, all
/// of them logged in one line and carried by name. `main` asks before any
/// store is read or written and, on `Some`, refuses every store write for the
/// session.
///
/// A capture run points each store at scratch through a harness hook; against
/// a build without that hook, the run would otherwise save over the trader's
/// real cockpit (decision DS7). Refusing the session's writes, rather than
/// guessing which variable meant what, is the one answer that cannot write
/// half of it. Only the prefix is spelled here: no hook name is.
pub(crate) fn persistence_refusal<'a>(
    environment: impl Iterator<Item = &'a str>,
    registered: &std::collections::BTreeSet<&'static str>,
) -> Option<quantick_workspace::write_refusal::WritesRefused> {
    let unknown = crate::hooks::unknown_hooks(environment, registered);
    if unknown.is_empty() {
        return None;
    }
    let names = unknown.join(", ");
    tracing::warn!(
        target: "quantick::app",
        event_code = "UNKNOWN_HOOK",
        hooks = %names,
        action = "store_writes_refused",
        "this build reads none of these; nothing is saved this session. \
         Check the spelling against .claude/skills/ui-harness/references/hook-registry.md; \
         harness hooks need a `--features harness` build"
    );
    Some(quantick_workspace::write_refusal::WritesRefused { hooks: unknown })
}

static OPERATOR_PATHS: std::sync::OnceLock<OperatorPaths> = std::sync::OnceLock::new();

/// Hand the stores their folders. Called once by `main`, before any store is
/// read; a second call is ignored.
pub(crate) fn install(paths: OperatorPaths) {
    let _ = OPERATOR_PATHS.set(paths);
}

/// The operator's folders for this run. Nothing installed — every test —
/// means no override, so a test never reads the trader's own environment.
pub(crate) fn operator_paths() -> &'static OperatorPaths {
    OPERATOR_PATHS.get_or_init(OperatorPaths::default)
}

crate::hooks::declare_hooks![
    "QUANTICK_BOOK_DEPTH",
    "QUANTICK_BUBBLES",
    "QUANTICK_CONFIG",
    "QUANTICK_CONTROL_ACCESS",
    "QUANTICK_DEALS_DIR",
    "QUANTICK_DEFAULT_FEED",
    "QUANTICK_DEFAULT_SYMBOL",
    "QUANTICK_INDICATORS_DIR",
    "QUANTICK_LOG_FORMAT",
    "QUANTICK_REPLAY_DIR",
    "QUANTICK_STRATEGIES_DIR",
    "QUANTICK_TRADES_DIR",
    "QUANTICK_THEME"
];

#[cfg(test)]
mod launch_config_tests;
