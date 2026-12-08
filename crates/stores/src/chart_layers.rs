//! The chart-layer visibility file: which layers the trader switched on or
//! off, read at startup and written when a switch flips.
//!
//! The file records each layer's *state*, not a list of hidden ones, because
//! the layers do not share one default. An absent entry means "whatever the
//! app decided", which is what keeps a feed's preset and the autostart env
//! vars behaving exactly as they did before this file existed.
//!
//! What a *fresh* install opens with is `config/chart-layers.toml`, compiled
//! into the binary ([`EMBEDDED_DEFAULT`]) and read whenever the trader has no
//! file of their own. Opening state is a product decision someone may want
//! different, so it is shipped config like `feeds.toml` and `bubbles.toml`,
//! never a `Default` impl or a `set_*(false)` at startup — those put it where
//! it cannot be changed without a build. Today that file opens every flow
//! layer and holds back only the backfill divider.
//!
//! Same store discipline as the indicator state: a versioned TOML next to the
//! config (override with `QUANTICK_CHART_LAYERS`), read once at startup,
//! written when a switch flips, temp-file-and-rename so a crash mid-write
//! cannot leave half a file behind. Anything unreadable falls back to the
//! shipped default rather than to a half-read file.
//!
//! The registry is the caller's: the window builds it from its render
//! registry and hands it in, so an extension layer resolves here without this
//! crate knowing who draws it. The log target stays `quantick::app`, where
//! the harness and the trader's log already look for these event codes.

use std::collections::BTreeMap;
use std::path::Path;

use quantick_layers::{ChartLayer, DocumentError, LayerDocument, LayerRegistry};

/// What a launch opens with when the trader has no file of their own, shipped
/// as config rather than decided by a field initialiser: which layers a fresh
/// chart draws is a product decision someone may want different, and burying
/// it in a `Default` impl puts it where no one can change it without a build.
/// Same discipline as `feeds.toml` and `bubbles.toml`.
pub const EMBEDDED_DEFAULT: &str = include_str!("../../ui-egui/config/chart-layers.toml");

/// Load the stored visibility **over** [`shipped_default`], falling back to the
/// shipped answer alone when the file is missing, unreadable or from an unknown
/// version — all three mean "we do not know what this trader chose", which is
/// the question a first launch asks. Unknown ids are dropped one by one, so a
/// file from a newer build still restores the layers this one has.
///
/// The trader's file is laid *on top of* the shipped one rather than replacing
/// it, and that is the whole difference between this reader and the one that
/// shipped the defaults. A layer the file does not mention has no answer in it,
/// and the two candidate readings of that silence are not equal:
///
/// - "whatever the code decides" — which for all four flow layers is *off*
///   (the chart pane's field initialisers, and the `set_depth_visible(false)`
///   at startup), so an older file pins them off forever;
/// - "whatever this build ships" — the answer in `config/chart-layers.toml`.
///
/// The first reading is why shipping the defaults changed nothing for anyone
/// who already had a cockpit: their file predated the flow-layer keys, so it
/// answered "off" to a question it had never been asked. Worse, it then froze:
/// the window's layer maintenance rewrites the *whole* map on the first switch
/// of the session, so one unrelated click turns a silent file into an explicit
/// `heatmap = false`. A default nobody can receive is not a default, so
/// silence now means the shipped answer.
///
/// What that costs is precise and small: a layer absent from **both** files is
/// still the app's to decide — `lane_marks` is the one, deliberately, because
/// the order-flow preset is its home. And an explicit `false` in the trader's
/// file still outranks everything, which is the promise that makes a shipped
/// default acceptable at all (`the_traders_own_choice_outranks_the_shipped_default`).
#[must_use]
pub fn load(path: &Path, registry: &LayerRegistry) -> BTreeMap<ChartLayer, bool> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return shipped_default(registry);
    };
    let stored = match LayerDocument::parse(&text) {
        Ok(file) => file,
        Err(DocumentError::Version(version)) => {
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "CHART_LAYERS_VERSION",
                path = %path.display(),
                version,
                action = "keeping_shipped_visibility",
                "chart layer file is from an unknown version"
            );
            return shipped_default(registry);
        }
        Err(error) => {
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "CHART_LAYERS_UNREADABLE",
                path = %path.display(),
                %error,
                action = "keeping_shipped_visibility",
                "chart layer file is unreadable"
            );
            return shipped_default(registry);
        }
    };
    // The trader's answers over the shipped ones, never instead of them.
    let mut states = shipped_default(registry);
    states.extend(stored.resolve(registry));
    states
}

/// The built-in opening state, from the config compiled into the binary.
///
/// A launch with no file of the trader's own lands here, and so does one whose
/// file this build cannot read: an unreadable file means "we do not know what
/// they chose", which is the same question a first launch asks, and answering
/// it from the shipped file keeps one answer instead of two.
///
/// The file is tracked, so a parse failure is a build-time mistake rather than
/// anything a user did — `the_shipped_default_parses_and_opens_the_flow_layers`
/// is what catches it. At runtime an empty map is the honest fallback: it
/// means "the code decides", exactly as it did before this file existed.
#[must_use]
pub fn shipped_default(registry: &LayerRegistry) -> BTreeMap<ChartLayer, bool> {
    LayerDocument::restore(EMBEDDED_DEFAULT, None, registry)
}

/// Write the current visibility of every layer this file owns. Best effort: a
/// session that writes no store returns quietly, any other failure is logged.
pub fn save(path: &Path, states: &BTreeMap<ChartLayer, bool>) {
    if quantick_workspace::write_refusal::guard_write(path).is_err() {
        return;
    }
    let Ok(text) = LayerDocument::encode(states) else {
        tracing::warn!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "CHART_LAYERS_WRITE_FAILED",
            action = "layers_not_saved",
            "could not serialize the chart layer visibility"
        );
        return;
    };
    if let Err(error) = crate::atomic_write::atomic_write(path, text) {
        tracing::warn!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "CHART_LAYERS_WRITE_FAILED",
            path = %path.display(),
            %error,
            action = "layers_not_saved",
            "could not save the chart layer visibility"
        );
    }
}

#[cfg(test)]
#[path = "chart_layers_tests.rs"]
mod tests;
