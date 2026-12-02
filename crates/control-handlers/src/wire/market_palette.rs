//! Open a market: the palette, the open itself and taking a market the
//! trader added back out of its venue's list. The palette and these calls
//! decide through one headless list (`quantick_workspace::market_list`).
use quantick_control::registry::{EffectPersistence, IdempotencyPolicy};
use quantick_control::wire::WireU64;
use quantick_control_host::authority::{
    CATALOG_MODULE_ID, DESK_PERMISSIONS, LAYOUT_PERMISSIONS, MARKET_MODULE_ID, Posture, Spec,
    TRANSIENT,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::wire::readback::{EVERY_OPTIONAL_TEST, Readback, journal, snapshot};

const RESULT_MAX_BYTES: usize = 1024;

pub const MARKET_OPEN_CAPABILITY_ID: &str = "market.open";
pub const MARKET_PALETTE_OPEN_CAPABILITY_ID: &str = "market.palette.open";
pub const CATALOG_REMOVE_CAPABILITY_ID: &str = "catalog.remove";
/// The palette came up, with the query its field holds.
pub const PALETTE_OPENED_EVENT_KIND: &str = "market.palette.opened";

/// Open a configured market, or focus the tab that already shows it so.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MarketOpenInput {
    /// A feed id from `feed.status.sources`.
    pub feed: String,
    pub symbol: String,
    /// The flow pane's bar as `kind:size` (`tick:50`, `time:1m`). Left out,
    /// the market's own: an open tab's, else the one it last closed on, else
    /// the feed's `default_bars`, else the active tab's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bar: Option<String>,
    /// A name from `workspace.list`. Left out, `Default`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    /// Open without leaving the tab on screen.
    #[serde(default)]
    pub background: bool,
}

/// The tab that shows the market now.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct MarketOpenResult {
    pub tab_id: WireU64,
    /// True when a tab already showed this market on this bar and workspace
    /// and was focused; nothing new opened.
    pub focused: bool,
    pub feed: String,
    pub symbol: String,
    pub bar: String,
    pub workspace: String,
    pub background: bool,
}

/// Put the palette on screen.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MarketPaletteOpenInput {
    /// What the field starts with; `>` lists commands.
    #[serde(default)]
    pub query: String,
    /// Switch mode: Enter puts the active tab on the chosen market (through
    /// `tab.market.set`) instead of opening a tab, as the toolbar's market
    /// button does.
    #[serde(default)]
    pub switch: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct MarketPaletteOpenResult {
    pub query: String,
    pub switch: bool,
}

/// Take a market the trader added out of its venue's list.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CatalogRemoveInput {
    pub feed: String,
    pub symbol: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct CatalogRemoveResult {
    pub feed: String,
    pub symbol: String,
}

/// A transient call whose answer is capped at [`RESULT_MAX_BYTES`].
const BOUNDED: Posture = Posture {
    cost: RESULT_MAX_BYTES,
    ..TRANSIENT
};

pub const MARKET_OPEN: Spec = Spec {
    id: MARKET_OPEN_CAPABILITY_ID,
    module: MARKET_MODULE_ID,
    title: "Open a market in a tab",
    description: "Opens a configured feed and symbol in a new tab on a bar and a workspace, as the Open a market palette's Enter does. A tab already showing that market on the same bar and workspace is focused instead and the answer says focused true; the other tab is never changed. With background true the tab on screen stays. An unknown feed or symbol, a bar that does not parse or that the feed cannot build, and an unknown workspace are refused before anything opens.",
    permissions: LAYOUT_PERMISSIONS,
    stale_input_safety: Some(
        "A keyed repeat replays the first answer. An unkeyed repeat finds the tab the first call opened and focuses it.",
    ),
    posture: BOUNDED,
    pagination: None,
};

pub const MARKET_PALETTE_OPEN: Spec = Spec {
    id: MARKET_PALETTE_OPEN_CAPABILITY_ID,
    module: MARKET_MODULE_ID,
    title: "Show the Open a market palette",
    description: "Puts the Open a market palette over the chart, as + and Ctrl+T do, with the field holding query, and journals market.palette.opened. Nothing opens until Enter or market.open. With switch true it opens in switch mode, as the toolbar's market button does: Enter switches the active tab (tab.market.set) or rolls it to its next contract (feed.contract.roll); refused when the active tab is a recording.",
    permissions: LAYOUT_PERMISSIONS,
    stale_input_safety: Some(
        "Showing the palette twice is the same state, with the field reset to query.",
    ),
    posture: BOUNDED,
    pagination: None,
};

pub const CATALOG_REMOVE: Spec = Spec {
    id: CATALOG_REMOVE_CAPABILITY_ID,
    module: CATALOG_MODULE_ID,
    title: "Remove a market you added",
    description: "Takes a symbol the trader added back out of its feed's list and out of the added-symbols file, as Delete on its palette row does. Refused with the reason for a symbol the config file declares and for one a tab is showing; close the tab first.",
    permissions: DESK_PERMISSIONS,
    stale_input_safety: Some("A repeat finds the symbol gone and is refused; nothing changes."),
    posture: Posture {
        persistence: EffectPersistence::Durable,
        ..BOUNDED
    },
    pagination: None,
};

pub const READBACKS: &[Readback] = &[
    snapshot(
        MARKET_OPEN_CAPABILITY_ID,
        IdempotencyPolicy::Optional,
        crate::wire::workspace::SCOPE_ID,
        "tabs[].tab_id",
        "a tab with the answer's tab_id shows the market, active unless background",
        &[EVERY_OPTIONAL_TEST],
    ),
    journal(
        MARKET_PALETTE_OPEN_CAPABILITY_ID,
        IdempotencyPolicy::Optional,
        PALETTE_OPENED_EVENT_KIND,
        "payload.query",
        "an event after the pre-call cursor names the query and the mode",
        &[EVERY_OPTIONAL_TEST],
    ),
    snapshot(
        CATALOG_REMOVE_CAPABILITY_ID,
        IdempotencyPolicy::Optional,
        crate::wire::recovery::FEED_SCOPE_ID,
        "sources[].symbols",
        "the feed's symbols no longer list the symbol",
        &[EVERY_OPTIONAL_TEST],
    ),
];

pub fn documents() -> Vec<(&'static str, serde_json::Value)> {
    use quantick_control::schema::generated_schema as schema;
    vec![
        (
            "market-open-input-v1.schema.json",
            schema::<MarketOpenInput>(),
        ),
        (
            "market-open-result-v1.schema.json",
            schema::<MarketOpenResult>(),
        ),
        (
            "market-palette-open-input-v1.schema.json",
            schema::<MarketPaletteOpenInput>(),
        ),
        (
            "market-palette-open-result-v1.schema.json",
            schema::<MarketPaletteOpenResult>(),
        ),
        (
            "catalog-remove-input-v1.schema.json",
            schema::<CatalogRemoveInput>(),
        ),
        (
            "catalog-remove-result-v1.schema.json",
            schema::<CatalogRemoveResult>(),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn inputs_default_what_they_may_and_refuse_extra_fields() {
        let open: MarketOpenInput =
            serde_json::from_value(json!({"feed": "binance", "symbol": "BTCUSDT"})).unwrap();
        assert_eq!(
            (open.bar, open.workspace, open.background),
            (None, None, false)
        );
        assert!(serde_json::from_value::<MarketOpenInput>(json!({"feed": "binance"})).is_err());
        assert!(
            serde_json::from_value::<MarketOpenInput>(
                json!({"feed": "binance", "symbol": "BTCUSDT", "tab": 1})
            )
            .is_err()
        );
        let palette: MarketPaletteOpenInput = serde_json::from_value(json!({})).unwrap();
        assert_eq!(palette.query, "");
        assert!(serde_json::from_value::<CatalogRemoveInput>(json!({"feed": "binance"})).is_err());
    }

    #[test]
    fn removing_writes_the_desk_and_opening_does_not() {
        assert_eq!(CATALOG_REMOVE.permissions, DESK_PERMISSIONS);
        assert_eq!(MARKET_OPEN.permissions, LAYOUT_PERMISSIONS);
        assert_eq!(
            CATALOG_REMOVE.posture.persistence,
            EffectPersistence::Durable
        );
    }
}
