//! Open a market: the palette, the list it shows, the open itself, and
//! adding a market to its venue's list or taking one the trader added back
//! out. The palette and these calls decide through one headless list
//! (`quantick_workspace::market_list`).
use quantick_control::registry::{EffectPersistence, IdempotencyPolicy};
use quantick_control::wire::WireU64;
use quantick_control_host::authority::{
    CATALOG_MODULE_ID, DESK_PERMISSIONS, LAYOUT_PERMISSIONS, MARKET_MODULE_ID,
    OBSERVE_PERMISSION_ID, Posture, READ, Spec, TRANSIENT,
};
use quantick_engine::bar_registry::BUILTIN_BARS;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::command::{CommandId, Invoke};
use crate::readback::{EVERY_OPTIONAL_TEST, Expect, Readback, journal, snapshot};

const RESULT_MAX_BYTES: usize = 1024;

pub const MARKET_OPEN_CAPABILITY_ID: &str = "market.open";
pub const MARKET_PALETTE_OPEN_CAPABILITY_ID: &str = "market.palette.open";
pub const CATALOG_REMOVE_CAPABILITY_ID: &str = "catalog.remove";
pub const CATALOG_ADD_CAPABILITY_ID: &str = "catalog.add";
/// `details.code` of a catalog edit refused because the added-symbols file
/// could not be written; the edit changed nothing and may be retried.
pub const CATALOG_WRITE_FAILED_CODE: &str = "catalog.write_failed";
/// `details.code` of a catalog edit refused because this session writes no
/// store (set once at launch); the edit changed nothing and a retry in this
/// session is refused again.
pub const CATALOG_WRITES_REFUSED_CODE: &str = "catalog.writes_refused";
pub const MARKET_LIST_CAPABILITY_ID: &str = "market.list";
/// The most rows one listing carries; the rest are counted, not sent.
pub const MAX_LISTED_MARKETS: usize = 200;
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

/// Put a symbol in a venue's list, as the palette's no-match row does
/// before it opens the market.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CatalogAddInput {
    /// A feed id from `feed.status.sources`.
    pub feed: String,
    /// The symbol exactly as the venue spells it.
    pub symbol: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct CatalogAddResult {
    pub feed: String,
    pub symbol: String,
}

/// List the markets the palette would show for `query`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MarketListInput {
    /// What the palette's field would hold; empty browses. A query starting
    /// with `>` lists the palette's commands and is refused here.
    #[serde(default)]
    pub query: String,
}

/// Where a row's market comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MarketKind {
    Live,
    /// A recording playing in a tab.
    Replay,
    /// Listed so a trader knows it is coming; it cannot be opened.
    ComingSoon,
}

/// What a row says about its market, by its `state` name.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum MarketListStatus {
    Live,
    /// Shown in the tab at this one-based place; `market.open` focuses it.
    OpenTab {
        tab: u32,
    },
    /// Its tab waits for the MetaTrader bridge to stream.
    WaitingForBridge,
    /// Its tab closed at this `HH:MM`.
    Closed {
        at: String,
    },
    Replay,
    ComingSoon,
    /// No market matched: `catalog.add` puts the query in this venue.
    Add,
    /// Switch mode only: the market the switched tab shows now.
    ThisTab,
    /// Switch mode only: the contract the tab would roll to from `from`.
    Roll {
        from: String,
        refused: bool,
    },
}

/// One market, as its palette row shows it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct MarketListRow {
    pub feed: String,
    pub venue: String,
    pub symbol: String,
    pub asset: String,
    pub kind: MarketKind,
    /// The trader added it; `catalog.remove` can take it back out.
    pub user_added: bool,
    pub status: MarketListStatus,
    /// The bar `market.open` opens it on when none is named; absent when a
    /// new tab takes `inherited_bar`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bar: Option<String>,
    /// The context charts it reopens with.
    pub context_bars: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct MarketListGroup {
    pub heading: String,
    pub rows: Vec<MarketListRow>,
}

/// The palette's list for the query, groups in its order.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct MarketListResult {
    pub groups: Vec<MarketListGroup>,
    /// The bar a market with none of its own opens on: the active tab's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inherited_bar: Option<String>,
    /// How many rows the list holds; more than sent when truncated.
    pub row_count: WireU64,
    pub truncated: bool,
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
    description: "Takes a symbol the trader added back out of its feed's list and out of the added-symbols file, as Delete on its palette row does. Refused with the reason for a symbol the config file declares and for one a tab is showing; close the tab first. When the added-symbols file cannot be written the symbol stays listed and the call is refused with control.capability_unavailable: details.code catalog.write_failed when the write failed, which a retry may land; catalog.writes_refused when saving is off for this session, which a retry here never changes.",
    permissions: DESK_PERMISSIONS,
    stale_input_safety: Some("A repeat finds the symbol gone and is refused; nothing changes."),
    posture: Posture {
        persistence: EffectPersistence::Durable,
        ..BOUNDED
    },
    pagination: None,
};

pub const CATALOG_ADD: Spec = Spec {
    id: CATALOG_ADD_CAPABILITY_ID,
    module: CATALOG_MODULE_ID,
    title: "Add a market to a venue's list",
    description: "Puts a symbol in its feed's list and in the added-symbols file, as Enter on the palette's no-match row does before it opens the market; market.open opens it after. The symbol is taken exactly as written. Refused with the reason for an unknown feed, a symbol the feed already offers (the config file's or one added before) and one the feed's config would reject; nothing is written then. When the added-symbols file cannot be written nothing is listed and the call is refused with control.capability_unavailable: details.code catalog.write_failed when the write failed, which a retry may land; catalog.writes_refused when saving is off for this session, which a retry here never changes.",
    permissions: DESK_PERMISSIONS,
    stale_input_safety: Some("A repeat finds the symbol listed and is refused; nothing changes."),
    posture: Posture {
        persistence: EffectPersistence::Durable,
        ..BOUNDED
    },
    pagination: None,
};

pub const MARKET_LIST: Spec = Spec {
    id: MARKET_LIST_CAPABILITY_ID,
    module: MARKET_MODULE_ID,
    title: "List markets as the Open a market palette does",
    description: "Answers the palette's list for query, groups in its order: empty browses (the open and recent markets, then each venue's), anything else filters by symbol, venue, asset or alias, and no match offers each live venue an add row (catalog.add). Each row gives feed, symbol, kind, user_added, its status (open_tab with its place, closed, add, ...), the bar market.open would open it on and its context charts. At most 200 rows are sent; row_count and truncated say how many there are. A query starting with > lists commands and is refused. Changes nothing.",
    permissions: &[OBSERVE_PERMISSION_ID, "observe.market"],
    stale_input_safety: None,
    posture: READ,
    pagination: None,
};

/// The palette's calls, each named with the input it decodes.
pub const OPEN_COMMAND: CommandId<MarketOpenInput> = CommandId::new(MARKET_OPEN_CAPABILITY_ID);
pub const PALETTE_OPEN_COMMAND: CommandId<MarketPaletteOpenInput> =
    CommandId::new(MARKET_PALETTE_OPEN_CAPABILITY_ID);
pub const CATALOG_REMOVE_COMMAND: CommandId<CatalogRemoveInput> =
    CommandId::new(CATALOG_REMOVE_CAPABILITY_ID);
pub const CATALOG_ADD_COMMAND: CommandId<CatalogAddInput> =
    CommandId::new(CATALOG_ADD_CAPABILITY_ID);
pub const LIST_COMMAND: CommandId<MarketListInput> = CommandId::new(MARKET_LIST_CAPABILITY_ID);

/// `market.palette.open` with an empty field, as `+`, Ctrl+T and Home's Open
/// a market show it; with `switch`, in switch mode, as the toolbar's market
/// button does.
#[must_use]
pub fn show_palette(switch: bool) -> Invoke {
    let input = MarketPaletteOpenInput {
        query: String::new(),
        switch,
    };
    Invoke::new(PALETTE_OPEN_COMMAND, &input)
}

pub const READBACKS: &[Readback] = &[
    snapshot(
        MARKET_OPEN_CAPABILITY_ID,
        IdempotencyPolicy::Optional,
        crate::workspace::SCOPE_ID,
        "tabs[].tab_id",
        "a tab with the answer's tab_id shows the market, active unless background",
        &[EVERY_OPTIONAL_TEST],
    )
    .replays_stateful(),
    journal(
        MARKET_PALETTE_OPEN_CAPABILITY_ID,
        IdempotencyPolicy::Optional,
        PALETTE_OPENED_EVENT_KIND,
        "payload.query",
        "an event after the pre-call cursor names the query and the mode",
        &[EVERY_OPTIONAL_TEST],
    )
    .replays(1, Expect::Moves, r#"{"query": "btc"}"#),
    snapshot(
        CATALOG_REMOVE_CAPABILITY_ID,
        IdempotencyPolicy::Optional,
        crate::recovery::FEED_SCOPE_ID,
        "sources[].symbols",
        "the feed's symbols no longer list the symbol",
        &[EVERY_OPTIONAL_TEST],
    )
    .replays_stateful(),
    snapshot(
        CATALOG_ADD_CAPABILITY_ID,
        IdempotencyPolicy::Optional,
        crate::recovery::FEED_SCOPE_ID,
        "sources[].symbols",
        "the feed's symbols list the symbol",
        &[EVERY_OPTIONAL_TEST],
    )
    .replays(
        1,
        Expect::Moves,
        r#"{"feed": {feed_id}, "symbol": "RETRYADDUSDT"}"#,
    ),
];

/// The size a bar kind opens on when the trader picks it: its registry
/// default, as the config writes it; empty for a kind the registry lacks.
#[must_use]
pub fn default_bar_size(kind: &str) -> String {
    (BUILTIN_BARS.find(kind)).map_or_else(
        |_| String::new(),
        |bar| bar.parameter.format(bar.parameter.default),
    )
}

#[cfg(test)]
#[path = "market_palette_tests.rs"]
mod market_palette_tests;
