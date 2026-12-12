//! Discovery for declared startup configuration and opt-in harness hooks.
//!
//! Each owner declares its `QUANTICK_*` names in `HOOKS`, beside the read;
//! [`owners`] joins those slices into the catalog. Two kinds exist.
//! *Configuration* is what an operator is told about in the README and docs;
//! the composition root (`crate::launch`) reads it once and it is always
//! compiled. Everything else — capture, demo, automation and fault hooks — is
//! a *harness* hook: it compiles only under its family's Cargo feature
//! (`scenario-harness`, `control-harness`, `drawing-harness`,
//! `quick-range-harness`; `harness` enables all four) or `cfg(test)`, and its
//! declaration is gated with it. A default binary therefore names, reads and
//! registers configuration and nothing else.
//!
//! `docs/ui-harness/hook-prose.md` owns each hook's behavior and required
//! feature. A `--features harness` build's `quantick-app --dump-hook-registry`
//! joins those descriptions with owner paths into
//! `.claude/skills/ui-harness/references/hook-registry.md`; any other build
//! refuses, because its declarations are not the whole registry. Authored
//! prose stays under `docs/`; the generated catalog is the skill's reference.
//!
//! The guard checks declarations, source names and documented names for
//! parity, reading source text, so a gated declaration still counts. Adding
//! an owner requires a declaration slice, one registration in its family's
//! table here and authored descriptions, followed by regeneration.
//!
//! Historical drift included the unimplemented `QUANTICK_DRAWING_MANAGER`
//! spelling alongside the real `QUANTICK_DRAWINGS_MANAGER`. Declaration
//! parity detects that mismatch; it does not establish runtime availability.
//!
//! At startup the composition root (`crate::launch::persistence_refusal`)
//! logs every name this build does not register, except the documented
//! [`NOT_HOOKS`] entries — a harness hook set against a build without its
//! feature included — and runs that session writing no store (decision DS7).

use std::collections::BTreeSet;

// The declaration half — the `HookSpec` type and the `declare_hooks!` macro
// that writes a module's slice — is defined in `quantick-operability` and
// re-exported through `quantick-feed` here, so every module in the workspace
// declares its hooks the same way and [`owners`] below can join them all.
//
// It sits there because the feed adapters and the headless launch scenario
// (`quantick_ui_model::launch_scenario`) both declare hooks and neither may
// depend on the other or on this crate. This module is still where the
// registry is: the owner tables, `NOT_HOOKS` and the startup warning are all
// below. The registry's markdown rendering sits in
// `quantick_feed::hooks::registry`.
pub(crate) use quantick_feed::hooks::{HookSpec, declare_hooks};

/// Scenario hook values the composition root captured; owners ask it by name
/// rather than reading the process environment.
#[cfg(any(feature = "scenario-harness", test))]
pub(crate) use quantick_feed::hooks::captured;

/// `QUANTICK_*` variables that are deliberately **not** launch hooks.
///
/// One definition, two readers. [`unknown_hooks`] skips them, so a build
/// that sets `QUANTICK_GIT_COMMIT` is not warned about its own build metadata;
/// and `crates/guards/src/generated.rs` parses this same table out of this
/// file, so the guard cannot demand a harness row for something the
/// application never reads. A second copy kept by hand in the guard would be
/// the duplicated truth this module exists to end, and it would drift the
/// first time either side gained an entry.
///
/// Each carries its reason, because an allowlist is how a parity guard is
/// quietly defeated: a reader who disagrees with an entry has something to
/// disagree with. A fixture that lives inside a `#[cfg(test)]` module needs no
/// entry: no build that ships reads it, and the guard skips those modules.
pub(crate) const NOT_HOOKS: &[(&str, &str)] = &[(
    "QUANTICK_GIT_COMMIT",
    "build metadata, read through `option_env!` at compile time and \n         reported in the control plane's system info. Setting it at runtime \n         does nothing.",
)];

/// Every module that owns hooks, with the path a reader should open to find
/// them, grouped by what compiles them.
///
/// The path is written out rather than derived because `module_path!()` gives
/// a Rust path and the registry has to name a file someone can open. The guard
/// checks the two agree: a slice registered under the wrong path, or a file
/// that reads a `QUANTICK_*` without registering a slice at all, is a finding.
///
/// [`CONFIGURATION`] is the composition root's operator configuration and is
/// always compiled. Every other table is a harness family and exists only in
/// a build with that family's feature (or under test) — as do the modules it
/// names — so a default build registers configuration and nothing else.
pub(crate) fn owners() -> Vec<(&'static str, &'static [HookSpec])> {
    #[allow(unused_mut)]
    let mut out = CONFIGURATION.to_vec();
    #[cfg(any(feature = "scenario-harness", test))]
    out.extend_from_slice(SCENARIO_OWNERS);
    #[cfg(any(feature = "control-harness", test))]
    out.extend_from_slice(CONTROL_OWNERS);
    #[cfg(any(feature = "drawing-harness", test))]
    out.extend_from_slice(DRAWING_OWNERS);
    #[cfg(any(feature = "quick-range-harness", test))]
    out.extend_from_slice(QUICK_RANGE_OWNERS);
    out
}

/// Whether every harness family is compiled into this build: the only build
/// whose declarations are the whole registry.
pub(crate) const ALL_FAMILIES: bool = cfg!(all(
    feature = "scenario-harness",
    feature = "control-harness",
    feature = "drawing-harness",
    feature = "quick-range-harness"
));

/// Operator configuration, read once by the composition root.
#[rustfmt::skip] const CONFIGURATION: &[(&str, &[HookSpec])] = &[("crates/ui-egui/src/launch.rs", crate::launch::HOOKS)];

/// Launch scenarios, scripted menus, demo stagers, capture isolation of the
/// stores, and the feed's fault injection: `scenario-harness`.
#[cfg(any(feature = "scenario-harness", test))] #[rustfmt::skip]
const SCENARIO_OWNERS: &[(&str, &[HookSpec])] = &[
    (
        "crates/ui-egui/src/surfaces/strategy_describe/mod.rs",
        crate::surfaces::strategy_describe::HOOKS,
    ),
    (
        "crates/ui-egui/src/surfaces/alerts/mod.rs",
        crate::surfaces::alerts::HOOKS,
    ),
    (
        "crates/ui-egui/src/surfaces/indicator_picker.rs",
        crate::surfaces::indicator_picker::HOOKS,
    ),
    (
        "crates/ui-model/src/launch_scenario.rs",
        quantick_ui_model::launch_scenario::HOOKS,
    ),
    (
        "crates/feed/src/metatrader/mod.rs",
        quantick_feed::metatrader::HOOKS,
    ),
    ("crates/feed/src/lib.rs", quantick_feed::HOOKS),
    ("crates/feed/src/stall.rs", quantick_feed::stall::HOOKS),
    ("crates/ui-egui/src/feed_notice.rs", crate::feed_notice::HOOKS),
    ("crates/ui-egui/src/loading.rs", crate::loading::HOOKS),
    (
        "crates/ui-egui/src/widget_surfaces/mod.rs",
        crate::widget_surfaces::HOOKS,
    ),
    (
        "crates/ui-egui/src/app/canvas_wiring.rs",
        crate::app::canvas_wiring::HOOKS,
    ),
    ("crates/ui-egui/src/tab/layout.rs", crate::tab::layout::HOOKS),
    (
        "crates/ui-egui/src/footprint_config.rs",
        crate::footprint_config::HOOKS,
    ),
    (
        "crates/ui-egui/src/pane/frame_stages.rs",
        crate::pane::frame_stages::HOOKS,
    ),
    ("crates/ui-egui/src/frvp.rs", crate::frvp::HOOKS),
    (
        "crates/ui-egui/src/strategy_desk/window.rs",
        crate::strategy_desk::window::HOOKS,
    ),
    ("crates/ui-egui/src/harness.rs", crate::harness::HOOKS),
    (
        "crates/ui-model/src/harness.rs",
        quantick_ui_model::harness::HOOKS,
    ),
    ("crates/ui-egui/src/store_home.rs", crate::store_home::HOOKS),
    (
        "crates/ui-egui/src/launch/window.rs",
        crate::launch::window::HOOKS,
    ),
    (
        "crates/ui-egui/src/paper_account.rs",
        crate::paper_account::HOOKS,
    ),
    (
        "crates/ui-egui/src/paper_trading.rs",
        crate::paper_trading::HOOKS,
    ),
    (
        "crates/ui-egui/src/paper_trading/account_route.rs",
        crate::paper_trading::account_route::HOOKS,
    ),
    ("crates/ui-egui/src/replay_view.rs", crate::replay_view::HOOKS),
    (
        "crates/ui-egui/src/surfaces/agent_popup.rs",
        crate::surfaces::agent_popup::HOOKS,
    ),
    (
        "crates/ui-egui/src/surfaces/bar_switch.rs",
        crate::surfaces::bar_switch::HOOKS,
    ),
    (
        "crates/ui-egui/src/surfaces/chart_settings/mod.rs",
        crate::surfaces::chart_settings::HOOKS,
    ),
    (
        "crates/ui-egui/src/surfaces/indicator_preview.rs",
        crate::surfaces::indicator_preview::HOOKS,
    ),
    (
        "crates/ui-egui/src/surfaces/market_palette.rs",
        crate::surfaces::market_palette::HOOKS,
    ),
    (
        "crates/ui-egui/src/surfaces/toast.rs",
        crate::surfaces::toast::HOOKS,
    ),
];

/// The control plane's launch scenarios: `control-harness`.
#[cfg(any(feature = "control-harness", test))]
const CONTROL_OWNERS: &[(&str, &[HookSpec])] = &[(
    "crates/ui-egui/src/app/control_host.rs",
    crate::app::control_host::HOOKS,
)];

/// The drawing rail and the drawing chrome's demos: `drawing-harness`.
#[cfg(any(feature = "drawing-harness", test))]
const DRAWING_OWNERS: &[(&str, &[HookSpec])] = &[
    (
        "crates/ui-model/src/tool_rail/launch_env.rs",
        quantick_ui_model::tool_rail::launch_env::HOOKS,
    ),
    (
        "crates/ui-model/src/drawing_chrome/scenario/launch_env.rs",
        quantick_ui_model::drawing_chrome::scenario::launch_env::HOOKS,
    ),
];

/// The quick-range demo: `quick-range-harness`.
#[cfg(any(feature = "quick-range-harness", test))]
const QUICK_RANGE_OWNERS: &[(&str, &[HookSpec])] = &[(
    "crates/ui-egui/src/surfaces/drawing_chrome/quick_range.rs",
    crate::surfaces::drawing_chrome::QUICK_RANGE_HOOKS,
)];

/// The scenario hooks the launch phase and the frame's scripted stages read,
/// captured once by the composition root and handed to the app.
#[cfg(any(feature = "scenario-harness", test))]
pub(crate) type ScenarioInputs = quantick_feed::hooks::CapturedInputs;

/// Every scenario owner's hooks, captured once; the same values are
/// [`captured::install`]ed for owners that ask by name.
#[cfg(feature = "scenario-harness")]
pub(crate) fn capture_scenario(
    lookup: impl FnMut(&str) -> Option<std::ffi::OsString>,
) -> ScenarioInputs {
    let inputs = ScenarioInputs::capture(SCENARIO_OWNERS, lookup);
    captured::install(&inputs);
    inputs
}

#[cfg(test)]
pub(crate) fn scenario_pairs(pairs: &[(&str, &str)]) -> ScenarioInputs {
    ScenarioInputs::from_pairs(SCENARIO_OWNERS, pairs)
}

/// The names a default build registers: the composition root's configuration.
#[cfg(test)]
pub(crate) fn configuration_names() -> BTreeSet<&'static str> {
    quantick_feed::hooks::names(CONFIGURATION)
}

/// Every declared hook, with the file that owns it, in name order.
pub(crate) fn all() -> Vec<(&'static str, &'static HookSpec)> {
    quantick_feed::hooks::catalog(&owners())
}

/// Every declared hook name.
pub(crate) fn declared_names() -> BTreeSet<&'static str> {
    quantick_feed::hooks::names(&owners())
}

/// The `QUANTICK_*` variables set in this environment that no slice declares
/// and [`NOT_HOOKS`] does not excuse; the comparison is
/// [`quantick_feed::hooks::undeclared`], with the environment injected.
pub(crate) fn unknown_hooks<'a>(
    environment: impl Iterator<Item = &'a str>,
    declared: &BTreeSet<&'static str>,
) -> Vec<String> {
    quantick_feed::hooks::undeclared(environment, declared, NOT_HOOKS)
}

/// The authored half, relative to the workspace root.
pub(crate) const PROSE_PATH: &str = "docs/ui-harness/hook-prose.md";

/// Why the hook registry cannot be rendered.
#[derive(Debug)]
pub(crate) enum RegistryError {
    /// The build compiles only part of the registry.
    PartialBuild,
    /// The crate is not two levels below the workspace root.
    NoWorkspaceRoot,
    /// The authored half could not be read; carries the system's reason.
    Prose(String),
}

impl std::fmt::Display for RegistryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::PartialBuild => f.write_str(
                "this build compiles only part of the hook registry; run \
                 `cargo run -p quantick-ui-egui --features harness -- --dump-hook-registry`",
            ),
            Self::NoWorkspaceRoot => {
                f.write_str("crates/ui-egui sits two levels below the workspace root")
            }
            Self::Prose(reason) => write!(f, "{PROSE_PATH}: {reason}"),
        }
    }
}

impl std::error::Error for RegistryError {}

/// Render `.claude/skills/ui-harness/references/hook-registry.md`.
///
/// Declarations supply names and owner paths; only a build with every harness
/// family compiles them all, so any other build refuses rather than write a
/// partial registry over the committed one. The authored `Reaches` cells
/// supply behavior and feature requirements; they are copied unchanged,
/// without reflow, truncation or summarizing.
pub(crate) fn hook_registry_markdown() -> Result<String, RegistryError> {
    if !ALL_FAMILIES && !cfg!(test) {
        return Err(RegistryError::PartialBuild);
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(std::path::Path::parent)
        .ok_or(RegistryError::NoWorkspaceRoot)?;
    let prose = std::fs::read_to_string(root.join(PROSE_PATH))
        .map_err(|error| RegistryError::Prose(error.to_string()))?;
    Ok(quantick_feed::hooks::registry::render_registry(
        &all(),
        &prose,
    ))
}

#[cfg(test)]
mod tests;
