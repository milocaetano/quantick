//! The forming bar's progress on a market's last-price tag, as a named call.
//!
//! The price axis menu's first row and `chart.price_tag.progress.set` switch
//! the same setting, kept per market (venue and asset) in the market
//! settings document: every pane of that market follows it, and it is never
//! a workspace or layout edit.

use quantick_control::{registry::IdempotencyPolicy, wire::WireU64};
use quantick_control_host::authority::{DURABLE, LAYOUT_PERMISSIONS};

use crate::chart::{MODULE_ID, SCOPE_ID};
use crate::readback::{EVERY_OPTIONAL_TEST, Expect, snapshot};

crate::define_capability! {
    pub const PRICE_TAG_PROGRESS_CAPABILITY_ID: &str = "chart.price_tag.progress.set";
    input: struct PriceTagProgressInput {
        /// The tab, as `chart.summary` lists it.
        pub tab_id: WireU64,
        /// A pane on that tab, as `chart.summary` lists it: the setting belongs to
        /// the market the pane shows, so every pane of that market follows.
        pub pane_id: WireU64,
        /// `true` prints the forming bar's progress under the last price.
        pub on: bool,
    },
    result: struct PriceTagProgressResult {
        pub tab_id: WireU64,
        pub pane_id: WireU64,
        /// The market's setting as it stands after the call.
        pub on: bool,
        /// Whether the call moved it; `false` when it already stood there.
        pub changed: bool,
    },
    spec: PRICE_TAG_PROGRESS = {
        module: MODULE_ID,
        title: "Show bar progress on the price tag",
        description: "Switches the second line of the last-price tag: how far the forming bar is from closing (done/target for a count rule, the time left on the market clock for a time rule, the running total for an imbalance rule). Kept for the market the pane shows (venue and asset) and saved with the market settings; every pane of that market follows. The price axis menu's first row makes the same change. On by default.",
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: Some(
            "Stable tab and pane IDs name the market before anything changes; setting the value it already has changes nothing, and chart.summary reports it as price_tag_progress.",
        ),
        posture: DURABLE,
    },
    readbacks: [
        snapshot(
            PRICE_TAG_PROGRESS_CAPABILITY_ID,
            IdempotencyPolicy::Optional,
            SCOPE_ID,
            "panes[].price_tag_progress",
            "every pane of the addressed pane's market reports the requested price_tag_progress",
            &[
                EVERY_OPTIONAL_TEST,
                "the_price_tag_progress_call_switches_the_market_and_reads_it_back",
            ],
        )
        .replays(
            1,
            Expect::Moves,
            r#"{"tab_id": {tab_id}, "pane_id": {pane_id}, "on": false}"#,
        ),
    ],
    documents: [
        ("chart-price-tag-progress-input-v1.schema.json", PriceTagProgressInput),
        ("chart-price-tag-progress-result-v1.schema.json", PriceTagProgressResult),
    ],
}

impl PriceTagProgressInput {
    /// What the call answers once the market's setting stands as asked.
    #[must_use]
    pub fn result(&self, changed: bool) -> PriceTagProgressResult {
        PriceTagProgressResult {
            tab_id: self.tab_id,
            pane_id: self.pane_id,
            on: self.on,
            changed,
        }
    }
}
