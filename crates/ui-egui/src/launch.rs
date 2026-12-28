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

use quantick_stores::launch_env::{LaunchEnv, restore_size};

// Gated inside the file (`#![cfg]`): the window hooks are harness.
pub(crate) mod window;

/// The commit this binary was built from, when the build said so. Build
/// metadata read at compile time; setting the variable at runtime does nothing.
pub(crate) const GIT_COMMIT: Option<&str> = option_env!("QUANTICK_GIT_COMMIT");

/// Everything the executable reads before it builds anything: the operator
/// configuration document, and in a harness build the window hooks.
#[derive(Default)]
pub(crate) struct LaunchConfig {
    pub env: LaunchEnv,
    #[cfg(any(feature = "harness", test))]
    pub window: window::WindowHooks,
}

impl LaunchConfig {
    /// Read every launch input, once, through `lookup`.
    pub fn capture(mut lookup: impl FnMut(&str) -> Option<OsString>) -> Self {
        Self {
            env: LaunchEnv::capture(&mut lookup),
            #[cfg(any(feature = "harness", test))]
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
        #[cfg(any(feature = "harness", test))]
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
pub(crate) fn persistence_refusal(
    unknown: Vec<String>,
) -> Option<quantick_workspace::write_refusal::WritesRefused> {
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
         Check the spelling against a `--features harness` build's \
         `--dump-hook-registry`; harness hooks need such a build"
    );
    Some(quantick_workspace::write_refusal::WritesRefused { hooks: unknown })
}

quantick_feed::hooks::declare_hooks![
    /// Binance REST depth size
    "QUANTICK_BOOK_DEPTH",
    /// `=<bubbles.toml>`: bubble preset override without touching tracked config
    "QUANTICK_BUBBLES",
    /// `=<toml>`: full feed/symbol config override (use a scratchpad toml; **never** edit the
    /// user's root `quantick.toml`)
    "QUANTICK_CONFIG",
    /// `=<1|screenshot>`: exact values; `screenshot` also ticks `observe.evidence` and
    /// `observe.screenshot`. Observer access **enabled on the first frame** through the panel
    /// button's own `enable`: a fresh token and loopback port, and a real descriptor published in
    /// the private runtime directory (`%LOCALAPPDATA%\Quantick\control\instances` on Windows),
    /// removed again on a clean exit. Pair with `QUANTICK_CONTROL_PANEL=1` to photograph the
    /// enabled state; connect a client (the `quantick-control-local` client or the MCP adapter) to
    /// photograph the clients list. A run killed mid-way leaves a stale descriptor behind, which
    /// discovery reports as an issue rather than an instance
    "QUANTICK_CONTROL_ACCESS",
    /// `=<dir>`: the folder that stands in for `Documents/Quantick` for one run, in every build:
    /// cockpit stores, trading lock and day, paper state, journal (`<dir>/paper-trades`), deals,
    /// replay folder, broker clock cache and run logs. Nothing is rescued or consolidated into it. **Set it
    /// on every test or harness launch**; the per-file hooks then only seed or move single files.
    "QUANTICK_DATA_DIR",
    /// `=<dir>`: redirects deal files to capture scratch
    "QUANTICK_DEALS_DIR",
    /// startup feed: a feed id from the config; `QUANTICK_DEFAULT_SYMBOL` names its symbol
    "QUANTICK_DEFAULT_FEED",
    /// startup symbol on `QUANTICK_DEFAULT_FEED`
    "QUANTICK_DEFAULT_SYMBOL",
    /// `=<dir>`: where the `.js` script library is scanned from, default `./indicators` beside the
    /// working directory. Scanned once at startup, so it decides the session's indicator menu:
    /// point it at a fixture folder to photograph the menu, the attach dialog or a load error
    /// against known scripts. A loaded file-backed script still follows its file, reloading on
    /// save.
    "QUANTICK_INDICATORS_DIR",
    /// `=json`: **newline-delimited JSON on stderr** instead of the human format, one object per
    /// event with the span list flattened in. What makes a validation run's log readable by
    /// something other than a person: `APP_HEALTH_SUMMARY`, `APP_SLOW_FRAMES` and every feed event
    /// become fields to filter on rather than prose to scrape, which is how a capture proves a
    /// frame budget held rather than asserting it. Any value other than `json` (case-insensitive)
    /// leaves the human format alone.
    "QUANTICK_LOG_FORMAT",
    /// the folder recorded sessions are played from (deterministic tape → deterministic screen). It
    /// is **per-run**: without the hook the browser opens on the trader's stored pick, else
    /// `Documents/Quantick/replay`, and a run under the hook never rewrites that pick — so pointing
    /// a validation run at a scratch folder is safe, unlike the workspace and paper-state files
    /// beside it
    "QUANTICK_REPLAY_DIR",
    /// `=<dir>`: the strategy library `strategy.script.*` reads per call; default `./strategies`.
    "QUANTICK_STRATEGIES_DIR",
    /// paper-trading journal location (point at scratch — and note the absent-default is the user's
    /// documents folder, `Documents/Quantick/paper-trades`, so an unhooked run touches real
    /// history)
    "QUANTICK_TRADES_DIR",
    /// `=<toml>`: appearance file override (all builds); read once, never automatically rewritten.
    /// Use a scratch copy for captures. See `docs/appearance.md`.
    "QUANTICK_THEME"
];

#[cfg(test)]
mod launch_config_tests;
