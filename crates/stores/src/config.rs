//! Feed & asset configuration, loaded from TOML rather than hard-coded: which
//! feeds exist, which backend ([`ProviderKind`]) streams each, their symbols, and
//! what to open on.
//!
//! Resolution order (see `load`): `QUANTICK_CONFIG`, then `quantick.toml` in the
//! working directory, then the embedded default. A present but malformed external
//! file is a hard error, never silently ignored.

use crate::StoreError;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;

mod asset_modes;
mod contract_rolls;
mod costs;
mod icons;
mod market_asset;
mod sections;
mod widgets;
pub use asset_modes::AssetMode;
pub use costs::{CommissionBasis, CostSetup};
pub use icons::{AssetIcon, ICON_GLYPH_MAX_CHARS};
pub use sections::parse_with_private_section;
pub use widgets::{DEFAULT_BIG_TRADE_PRESETS, NotionalKind, WidgetSetup};

use crate::symbols_file::AddedSymbols;
use quantick_sources::history_reach;

// The feed-shaped config lives in `quantick-sources`; re-exported under its old
// names. `Mt5Endpoint` is absent: no caller here names it.
pub use quantick_sources::config::{
    BackfillState, BrokerSettings, FeedCapabilities, HistoryBoundary, MetaTraderBrokerSettings,
    MetaTraderSettings, Mt5SideSource, ProviderKind, TapeBackfill, split_host_port,
};

/// The shipped default (`crates/ui-egui/config/feeds.toml`), embedded so the app runs
/// with no external file present.
pub const EMBEDDED_DEFAULT: &str = include_str!("../../ui-egui/config/feeds.toml");

pub const CONFIG_FILENAME: &str = "quantick.toml";

/// The tick size a flow pane opens on when neither the saved workspace nor the
/// feed's `default_bars` names a spec.
pub const FACTORY_TICK_SIZE: u64 = 50;

#[must_use]
pub fn factory_flow_spec() -> quantick_chart::state::BarConfiguration {
    quantick_chart::state::BarSpec::Tick(FACTORY_TICK_SIZE).into()
}

pub use quantick_workspace::arrangement_document::DeclaredLayout;

/// Why [`AppConfig::add_symbol`] or [`AppConfig::remove_symbol`] changed
/// nothing; the caller words the trader's message from it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SymbolEditRefusal {
    /// The config has no feed with that id.
    UnknownFeed,
    /// An add: the feed already offers the symbol.
    AlreadyOffered,
    /// A remove: the feed does not offer the symbol.
    NotListed,
    /// A remove: the symbol is the feed's only one.
    LastSymbol,
    /// A remove: the config file ships the symbol ([`FeedConfig::ships`]),
    /// and the sidecar records only additions, so taking it out would undo
    /// itself at the next launch. Only
    /// [`crate::symbol_catalog::SymbolCatalog`] decides it.
    ShippedByConfig,
}

/// One feed as the config declares it. `remote = "Self"` makes the derive an
/// inherent function, so the `Deserialize` impl can keep the declared list.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(remote = "Self")]
pub struct FeedConfig {
    /// Stable identifier, referenced by [`AppConfig::default_feed`] (unique).
    pub id: String,
    pub name: String,
    pub provider: ProviderKind,
    /// Identifier of the installed provider plugin when `provider = "plugin"`.
    /// Must be `None` for built-in providers.
    #[serde(default)]
    pub plugin_id: Option<String>,
    /// Assets offered for this feed; the first is used as a fallback when the
    /// current symbol is not valid for a newly selected feed.
    pub symbols: Vec<String>,
    /// Bubble preset applied when this feed is selected, by name. Absent, the panel
    /// keeps the trader's active appearance. An unknown name is reported and ignored.
    #[serde(default)]
    pub bubble_preset: Option<String>,
    /// Bubble presets per asset, overriding [`bubble_preset`](Self::bubble_preset).
    ///
    /// A key is an exact symbol or a `PREFIX*` family of dated contracts (`WIN*`);
    /// symbols it matches share one set of bubble settings (see [`Self::bubble_asset`]).
    /// Exact beats pattern, longer pattern beats shorter. Keys must match a symbol this
    /// feed offers (added symbols included); whether the preset name resolves is the
    /// presets file's business.
    #[serde(default)]
    pub symbol_bubble_presets: BTreeMap<String, String>,
    /// Families of dated contracts that are one market for its drawings (`"WDO*"`).
    /// A family here moves no saved bubble look.
    #[serde(default)]
    pub asset_families: Vec<String>,
    /// Other names an asset is searched by in "Open a market", keyed like
    /// the tables above: `"WIN*" = ["mini índice", "ibovespa"]`.
    #[serde(default)]
    pub asset_aliases: BTreeMap<String, Vec<String>>,
    /// Per-asset modes, keyed like [`symbol_bubble_presets`](Self::symbol_bubble_presets):
    /// what an asset gets only because the config switches it on
    /// ([`AssetMode`]). Keys must match a symbol this feed offers.
    #[serde(default)]
    pub symbol_asset_modes: BTreeMap<String, AssetMode>,
    /// Per-asset widget setup, keyed like [`symbol_bubble_presets`](Self::symbol_bubble_presets)
    /// ([`WidgetSetup`]): tick, notional unit and Big Trades thresholds.
    #[serde(default)]
    pub symbol_widgets: BTreeMap<String, WidgetSetup>,
    /// Per-asset paper fill costs, keyed like [`symbol_bubble_presets`](Self::symbol_bubble_presets)
    /// ([`CostSetup`]): commission, slippage in the widget tick, limit rule.
    #[serde(default)]
    pub symbol_costs: BTreeMap<String, CostSetup>,
    /// Per-asset tab icons, keyed like [`symbol_bubble_presets`](Self::symbol_bubble_presets)
    /// ([`AssetIcon`]): a glyph on a disc of the asset's colour.
    #[serde(default)]
    pub symbol_icons: BTreeMap<String, AssetIcon>,
    /// Which dated contract follows which: `contract_rolls = { "<symbol>" =
    /// "<next>" }`. Exact symbols, never a pattern. The one place a roll's
    /// target comes from ([`Self::next_contract`]).
    #[serde(default)]
    pub contract_rolls: BTreeMap<String, String>,
    /// The canvas layout a tab on this feed opens showing.
    /// The canvas layout a tab on this feed opens showing. Startup-scoped: it decides
    /// what a *new* tab looks like, never overrides a layout the user chose.
    #[serde(default)]
    pub default_layout: Option<DeclaredLayout>,
    /// The bar spec a tab on this feed opens on, as `kind:parameter` (`time:1m`,
    /// `tick:50`, `imbalance:volume:500`, ...; see `quantick_chart::state::BarSpec::parse`).
    /// When [`default_layout`](Self::default_layout) shows a time pane and this names a
    /// time spec, that pane opens on its interval too. Absent, the factory spec.
    #[serde(default)]
    pub default_bars: Option<String>,
    /// Whether a tab on this feed records the venue's session deal counter as soon as
    /// the bridge declares one, without a click on REC. MetaTrader feeds only; a
    /// default the trader's saved workspace choice overrides. Off when absent.
    #[serde(default)]
    pub record_deals: bool,
    /// The venue's short code on a market tab's tag (`BIN`, `HL`, `MT5`);
    /// the full [`name`](Self::name) stays in the tab's hover. Absent, the tag
    /// reads the name's initials ([`AppConfig::feed_code`]).
    #[serde(default)]
    pub short_name: Option<String>,
    /// How far behind this feed a chart may fall before new entries pause:
    /// `sync = { max_latency_ms = 500, max_tape_age_ms = 5000 }`, either key
    /// optional. Absent, those defaults.
    #[serde(default)]
    pub sync: quantick_sources::sync::SyncLimits,
    /// Seconds a websocket venue's trade stream may deliver no frame at all
    /// before it is dropped and reconnected, 1 to
    /// [`MAX_IDLE_TIMEOUT_SECS`](quantick_sources::reconnect::MAX_IDLE_TIMEOUT_SECS).
    /// Absent, [`DEFAULT_IDLE_TIMEOUT_SECS`](quantick_sources::reconnect::DEFAULT_IDLE_TIMEOUT_SECS).
    #[serde(default = "default_idle_timeout_secs")]
    pub idle_timeout_secs: u64,
    /// The symbols the config itself lists, kept apart before the sidecar's
    /// additions merge into [`symbols`](Self::symbols): what [`Self::ships`]
    /// answers. Never a key of the file: a declaration fills it.
    #[serde(skip)]
    pub shipped_symbols: Vec<String>,
    /// Venue chip from an installed plugin's manifest, overriding the `'P'` fallback.
    #[serde(skip)]
    pub plugin_chip: Option<char>,
    /// Whether an installed plugin declares itself bridged, overriding the default `true`.
    #[serde(skip)]
    pub plugin_bridged: Option<bool>,
}

impl<'de> Deserialize<'de> for FeedConfig {
    /// The feed as the config declares it, its own symbol list kept as
    /// [`FeedConfig::shipped_symbols`] before any sidecar addition merges in.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let mut feed = Self::deserialize(deserializer)?;
        feed.shipped_symbols.clone_from(&feed.symbols);
        Ok(feed)
    }
}

fn default_idle_timeout_secs() -> u64 {
    quantick_sources::reconnect::DEFAULT_IDLE_TIMEOUT_SECS
}

/// The most characters a venue code made of a name's initials takes.
pub const VENUE_INITIALS_MAX: usize = 4;

/// A venue tag for a feed whose config names no `short_name`: the uppercase
/// first character of each alphanumeric word of `name`, at most
/// [`VENUE_INITIALS_MAX`]: `MetaTrader 5 — Tickmill` is `M5T`.
#[must_use]
pub fn venue_initials(name: &str) -> String {
    let words = name.split(|c: char| !c.is_alphanumeric());
    let initials = words.filter_map(|word| word.chars().next());
    initials
        .flat_map(char::to_uppercase)
        .take(VENUE_INITIALS_MAX)
        .collect()
}

/// Marks a [`FeedConfig::symbol_bubble_presets`] key as a symbol prefix.
pub const SYMBOL_FAMILY_WILDCARD: char = '*';

/// The asset a symbol's bubble settings belong to, and the look it opens on
/// before the trader changes any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BubbleAsset {
    /// The stored settings' key: the matching declaration's key, or the symbol.
    pub key: String,
    pub preset: Option<String>,
    pub mode: Option<AssetMode>,
}

fn key_matches(key: &str, symbol: &str) -> bool {
    match key.strip_suffix(SYMBOL_FAMILY_WILDCARD) {
        Some(prefix) => !prefix.is_empty() && symbol.starts_with(prefix),
        None => key == symbol,
    }
}

/// The entry of a per-symbol table naming `symbol`: exact key, else longest family.
fn declared<'a, V>(table: &'a BTreeMap<String, V>, symbol: &str) -> Option<(&'a String, &'a V)> {
    table.get_key_value(symbol).or_else(|| {
        table
            .iter()
            .filter(|(key, _)| key_matches(key, symbol))
            .max_by_key(|(key, _)| key.len())
    })
}

impl FeedConfig {
    /// The feed a declaration naming only these four keys reads as: every
    /// other key at its default.
    #[must_use]
    pub fn new(id: &str, name: &str, provider: ProviderKind, symbols: &[&str]) -> Self {
        Self {
            id: id.to_owned(),
            name: name.to_owned(),
            provider,
            plugin_id: None,
            symbols: symbols.iter().map(|symbol| (*symbol).to_owned()).collect(),
            bubble_preset: None,
            symbol_bubble_presets: BTreeMap::new(),
            asset_families: Vec::new(),
            asset_aliases: BTreeMap::new(),
            symbol_asset_modes: BTreeMap::new(),
            symbol_widgets: BTreeMap::new(),
            symbol_costs: BTreeMap::new(),
            symbol_icons: BTreeMap::new(),
            contract_rolls: BTreeMap::new(),
            default_layout: None,
            default_bars: None,
            record_deals: false,
            short_name: None,
            sync: quantick_sources::sync::SyncLimits::default(),
            idle_timeout_secs: default_idle_timeout_secs(),
            shipped_symbols: symbols.iter().map(|symbol| (*symbol).to_owned()).collect(),
            plugin_chip: None,
            plugin_bridged: None,
        }
    }

    /// Whether the config itself lists `symbol`: it stays, whatever the
    /// sidecar records, since the sidecar can only add.
    #[must_use]
    pub fn ships(&self, symbol: &str) -> bool {
        self.shipped_symbols.iter().any(|shipped| shipped == symbol)
    }

    #[must_use]
    pub fn idle_timeout(&self) -> std::time::Duration {
        std::time::Duration::from_secs(self.idle_timeout_secs)
    }

    /// The asset `symbol` belongs to on this feed: its [mode](AssetMode)'s when one is
    /// switched on, else the exact key, else the longest family pattern, else the
    /// symbol alone on the feed-wide declaration.
    #[must_use]
    pub fn bubble_asset(&self, symbol: &str) -> BubbleAsset {
        self.mode_asset(symbol)
            .unwrap_or_else(|| self.plain_asset(symbol))
    }

    /// [`Self::bubble_asset`] as it reads with no mode switched on.
    fn plain_asset(&self, symbol: &str) -> BubbleAsset {
        self.declared_asset(symbol).unwrap_or_else(|| BubbleAsset {
            key: symbol.to_owned(),
            preset: self.bubble_preset.clone(),
            mode: None,
        })
    }

    fn declared_asset(&self, symbol: &str) -> Option<BubbleAsset> {
        declared(&self.symbol_bubble_presets, symbol).map(|(key, preset)| BubbleAsset {
            key: key.clone(),
            preset: Some(preset.clone()),
            mode: None,
        })
    }

    /// The bubble preset declared for `symbol`: its asset's entry, else feed-wide.
    #[must_use]
    pub fn bubble_preset_for(&self, symbol: &str) -> Option<String> {
        self.bubble_asset(symbol).preset
    }
}

/// Deal-recording options (`[deals]` in the TOML).
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct DealsSettings {
    /// Where recordings go, one folder per symbol. Relative paths resolve against the
    /// working directory; `QUANTICK_DEALS_DIR` overrides for one run. Absent,
    /// `deals/` in the cockpit home (`Documents/Quantick`).
    pub dir: Option<String>,
}

/// Paper-trading options (`[paper]` in the TOML).
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct PaperSettings {
    /// Where the simulator saves closed trades and exports. Absent,
    /// `Documents/Quantick/paper-trades`; relative paths resolve against the working
    /// directory; `QUANTICK_TRADES_DIR` overrides either for one run. Any producer
    /// writing the `quantick-trades` format here shows up in the Trades ledger.
    pub trades_dir: Option<String>,
}

impl PaperSettings {
    fn validate(&self) -> Result<(), StoreError> {
        if let Some(dir) = &self.trades_dir
            && dir.trim().is_empty()
        {
            return Err(StoreError::invalid(
                "paper.trades_dir must not be empty - drop the key to use the \
                 documents-folder default",
            ));
        }
        Ok(())
    }
}

/// How far a *load older* press reaches (`[history]` in the TOML).
///
/// In config rather than a `const`: defaults are sized on B3's index future, other
/// venues differ, and the trader cannot rebuild.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct HistorySettings {
    /// A stretch with no prints longer than this reads as the market having
    /// been closed rather than as a quiet patch. Minutes.
    pub session_gap_minutes: u32,
    /// Read and ignored, so a config written for the old *previous session* reach
    /// still loads. Minutes.
    pub previous_session_lead_minutes: u32,
    /// What a workspace saved with the old *by time* reach (token `span`) reaches back
    /// by, in minutes of **traded** time, rounded up to whole hours of the `hours:N`
    /// target it now loads as.
    pub reach_span_minutes: u32,
}

impl Default for HistorySettings {
    fn default() -> Self {
        Self {
            session_gap_minutes: (history_reach::SESSION_GAP_MS / 60_000) as u32,
            previous_session_lead_minutes: (history_reach::PREVIOUS_SESSION_LEAD_MS / 60_000)
                as u32,
            reach_span_minutes: (history_reach::DEFAULT_REACH_SPAN_MS / 60_000) as u32,
        }
    }
}

impl HistorySettings {
    #[must_use]
    pub fn reach_bounds(&self) -> history_reach::ReachBounds {
        history_reach::ReachBounds {
            session_gap_ms: i64::from(self.session_gap_minutes) * 60_000,
        }
    }

    fn validate(&self) -> Result<(), StoreError> {
        if self.reach_span_minutes == 0 {
            return Err(StoreError::invalid(
                "history.reach_span_minutes must be at least 1 - a span of zero \
                 would make the 'by time' reach a press that asks for nothing",
            ));
        }
        // No hours target reaches past the span cap; refused rather than silently clamped.
        let ceiling = history_reach::MAX_CAMPAIGN_SPAN_MS / 60_000;
        if i64::from(self.reach_span_minutes) > ceiling {
            return Err(StoreError::invalid(format!(
                "history.reach_span_minutes is {} but one run can reach at most \
                 {ceiling} minutes back - a larger span is a press that can never \
                 report having arrived",
                self.reach_span_minutes
            )));
        }
        if self.session_gap_minutes == 0 {
            return Err(StoreError::invalid(
                "history.session_gap_minutes must be at least 1 - a gap of zero \
                 would read every print as a new session",
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct AppConfig {
    /// The feed id the chart opens on.
    pub default_feed: String,
    /// The symbol the chart opens on (must belong to `default_feed`).
    pub default_symbol: String,
    pub feeds: Vec<FeedConfig>,
    /// MetaTrader bridge settings; defaults apply when the section is absent.
    #[serde(default)]
    pub metatrader: MetaTraderSettings,
    /// Broker execution settings (`[broker.metatrader]`); every broker is
    /// off when the section is absent.
    #[serde(default)]
    pub broker: BrokerSettings,
    #[serde(default)]
    pub paper: PaperSettings,
    #[serde(default)]
    pub deals: DealsSettings,
    #[serde(default)]
    pub history: HistorySettings,
}

impl AppConfig {
    #[must_use]
    pub fn feed(&self, id: &str) -> Option<&FeedConfig> {
        self.feeds.iter().find(|f| f.id == id)
    }

    /// The asset `symbol` belongs to in a tab on `feed_id`. The tab's feed decides
    /// first (exact key, else longest pattern); a symbol it offers stops there, on the
    /// feed-wide preset. Otherwise the key another feed declares (exact over pattern,
    /// longer over shorter), else the first offering feed's preset, else the tab
    /// feed's. A key declared on several feeds opens on the first one's preset. A
    /// symbol with an [asset mode](AssetMode) is decided by its offering feed alone.
    #[must_use]
    pub fn bubble_asset(&self, feed_id: &str, symbol: &str) -> BubbleAsset {
        self.mode_asset(feed_id, symbol)
            .unwrap_or_else(|| self.plain_bubble_asset(feed_id, symbol))
    }

    /// [`Self::bubble_asset`] with no mode switched on.
    fn plain_bubble_asset(&self, feed_id: &str, symbol: &str) -> BubbleAsset {
        let tab_feed = self.feed(feed_id);
        let offers = |feed: &FeedConfig| feed.symbols.iter().any(|offered| offered == symbol);
        let asset = match tab_feed {
            Some(feed) if offers(feed) => feed.plain_asset(symbol),
            _ => tab_feed
                .and_then(|feed| feed.declared_asset(symbol))
                .or_else(|| {
                    self.feeds
                        .iter()
                        .filter_map(|feed| feed.declared_asset(symbol))
                        .min_by_key(|asset| {
                            (asset.key != symbol, std::cmp::Reverse(asset.key.len()))
                        })
                })
                .or_else(|| {
                    let offering = self.feeds.iter().find(|feed| offers(feed));
                    offering.map(|feed| feed.plain_asset(symbol))
                })
                .unwrap_or_else(|| BubbleAsset {
                    key: symbol.to_owned(),
                    preset: tab_feed.and_then(|feed| feed.bubble_preset.clone()),
                    mode: None,
                }),
        };
        let first = self
            .feeds
            .iter()
            .find_map(|feed| feed.symbol_bubble_presets.get(&asset.key));
        BubbleAsset {
            preset: first.cloned().or(asset.preset),
            ..asset
        }
    }

    #[must_use]
    pub fn opening_bubble_presets(&self) -> std::collections::BTreeSet<String> {
        self.feeds
            .iter()
            .flat_map(|feed| {
                feed.bubble_preset
                    .iter()
                    .chain(feed.symbol_bubble_presets.values())
            })
            .cloned()
            .collect()
    }

    /// Fold the user's added symbols into the catalog, in place.
    ///
    /// Config order first, additions appended, no duplicates. Run *before*
    /// [`Self::validate`] so added symbols pass the same checks. An entry for an
    /// unknown feed is dropped with a log line.
    pub fn merge_added_symbols(&mut self, added: &AddedSymbols) {
        for (feed_id, symbols) in added.entries() {
            let Some(feed) = self.feeds.iter_mut().find(|feed| feed.id == feed_id) else {
                tracing::warn!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "SYMBOL_CATALOG_UNKNOWN_FEED",
                    feed = %feed_id,
                    symbols = symbols.len(),
                    action = "entries_skipped",
                    "the added-symbols file names a feed the config does not have"
                );
                continue;
            };
            for symbol in symbols {
                if !feed.symbols.iter().any(|existing| existing == symbol) {
                    feed.symbols.push(symbol.clone());
                }
            }
        }
    }

    /// Put `symbol` in feed `feed_id`'s list.
    ///
    /// # Errors
    /// [`SymbolEditRefusal::UnknownFeed`] or [`SymbolEditRefusal::AlreadyOffered`].
    pub fn add_symbol(&mut self, feed_id: &str, symbol: &str) -> Result<(), SymbolEditRefusal> {
        let Some(feed) = self.feeds.iter_mut().find(|feed| feed.id == feed_id) else {
            return Err(SymbolEditRefusal::UnknownFeed);
        };
        if feed.symbols.iter().any(|existing| existing == symbol) {
            return Err(SymbolEditRefusal::AlreadyOffered);
        }
        feed.symbols.push(symbol.to_owned());
        Ok(())
    }

    /// Whether feed `feed_id`'s list could give up `symbol`: never its last
    /// one, since `validate` rejects a feed with no symbols.
    ///
    /// # Errors
    /// [`SymbolEditRefusal::UnknownFeed`], [`SymbolEditRefusal::NotListed`] or
    /// [`SymbolEditRefusal::LastSymbol`], checked in that order.
    pub fn symbol_removal(&self, feed_id: &str, symbol: &str) -> Result<(), SymbolEditRefusal> {
        let Some(feed) = self.feed(feed_id) else {
            return Err(SymbolEditRefusal::UnknownFeed);
        };
        if !feed.symbols.iter().any(|existing| existing == symbol) {
            return Err(SymbolEditRefusal::NotListed);
        }
        if feed.symbols.iter().all(|existing| existing == symbol) {
            return Err(SymbolEditRefusal::LastSymbol);
        }
        Ok(())
    }

    /// Take `symbol` out of feed `feed_id`'s list.
    ///
    /// # Errors
    /// What [`Self::symbol_removal`] refuses; nothing changes then.
    pub fn remove_symbol(&mut self, feed_id: &str, symbol: &str) -> Result<(), SymbolEditRefusal> {
        self.symbol_removal(feed_id, symbol)?;
        for feed in self.feeds.iter_mut().filter(|feed| feed.id == feed_id) {
            feed.symbols.retain(|existing| existing != symbol);
        }
        Ok(())
    }

    /// `(id, label)` for every feed, for a picker; an unimplemented provider says "(soon)".
    #[must_use]
    pub fn feed_choices(&self) -> Vec<(String, String)> {
        self.feeds
            .iter()
            .map(|feed| {
                let label = if feed.provider.is_implemented() {
                    feed.name.clone()
                } else {
                    format!("{} (soon)", feed.name)
                };
                (feed.id.clone(), label)
            })
            .collect()
    }

    /// The display name of feed `id`, or its id when unknown.
    #[must_use]
    pub fn feed_name<'a>(&'a self, id: &'a str) -> &'a str {
        self.feed(id).map_or(id, |feed| feed.name.as_str())
    }

    /// The tab venue tag of feed `id`: its `short_name`, else [`venue_initials`] of its name.
    #[must_use]
    pub fn feed_code<'a>(&'a self, id: &'a str) -> Cow<'a, str> {
        match self.feed(id).and_then(|feed| feed.short_name.as_deref()) {
            Some(code) => Cow::Borrowed(code),
            None => Cow::Owned(venue_initials(self.feed_name(id))),
        }
    }

    /// The symbol feed `id` should show given a `wanted` selection.
    ///
    /// `Some(wanted)` when the feed offers it, otherwise the feed's first symbol.
    /// `None` when the feed is unknown or empty: leave the selection alone.
    #[must_use]
    pub fn resolve_symbol(&self, feed_id: &str, wanted: &str) -> Option<String> {
        let feed = self.feed(feed_id)?;
        if feed.symbols.iter().any(|symbol| symbol == wanted) {
            return Some(wanted.to_owned());
        }
        feed.symbols.first().cloned()
    }

    #[must_use]
    pub fn provider_of(&self, id: &str) -> Option<ProviderKind> {
        self.feed(id).map(|f| f.provider)
    }

    #[must_use]
    pub fn plugin_id_of(&self, id: &str) -> Option<&str> {
        self.feed(id).and_then(|f| f.plugin_id.as_deref())
    }

    /// Append a [`FeedConfig`] for every enabled installed plugin declaring
    /// [`quantick_sources::plugin::PluginCapabilityKind::MarketData`] that is
    /// not already present in [`Self::feeds`].
    pub fn register_installed_plugins(&mut self, registry: &crate::plugins::PluginRegistry) {
        use quantick_sources::plugin::PluginCapabilityKind;

        for plugin in registry.enabled_plugins() {
            let manifest = &plugin.manifest;
            if !manifest
                .capabilities
                .contains(&PluginCapabilityKind::MarketData)
            {
                continue;
            }
            if let Some(existing) = self.feeds.iter_mut().find(|feed| feed.id == manifest.id) {
                if existing.provider == ProviderKind::Plugin {
                    existing.plugin_chip.get_or_insert(manifest.chip);
                    existing.plugin_bridged.get_or_insert(manifest.bridged);
                }
                continue;
            }
            let symbols: Vec<&str> = manifest
                .default_symbols
                .iter()
                .map(String::as_str)
                .collect();
            let mut feed =
                FeedConfig::new(&manifest.id, &manifest.name, ProviderKind::Plugin, &symbols);
            feed.short_name = Some(manifest.short_name.clone());
            feed.plugin_id = Some(manifest.id.clone());
            feed.plugin_chip = Some(manifest.chip);
            feed.plugin_bridged = Some(manifest.bridged);
            self.feeds.push(feed);
        }
    }

    /// Discover enabled plugins under `<home>/plugins`, register them into
    /// [`Self::feeds`], and return their `(manifest, install_dir)` pairs for
    /// the feed host.
    #[must_use]
    pub fn load_installed_plugins_from_home(
        &mut self,
        home: Option<PathBuf>,
    ) -> Vec<(quantick_sources::plugin::PluginManifest, PathBuf)> {
        let Some(home) = home else {
            return Vec::new();
        };
        let registry = crate::plugins::PluginRegistry::discover(&home.join("plugins"));
        self.register_installed_plugins(&registry);
        registry.enabled_manifests()
    }

    #[must_use]
    pub fn idle_timeouts(&self) -> Vec<(ProviderKind, std::time::Duration)> {
        let timeout = |f: &FeedConfig| (f.provider, f.idle_timeout());
        self.feeds.iter().map(timeout).collect()
    }

    /// How far behind feed `id` a chart may fall; defaults for an unknown feed.
    #[must_use]
    pub fn sync_limits(&self, id: &str) -> quantick_sources::sync::SyncLimits {
        self.feed(id).map(|f| f.sync).unwrap_or_default()
    }

    #[must_use]
    pub fn records_deals(&self, id: &str) -> bool {
        self.feed(id).is_some_and(|f| f.record_deals)
    }

    /// Whether feed `id`'s markets record unasked: the saved choice, else the feed's.
    #[must_use]
    pub fn records_by_default(&self, saved: Option<bool>, id: &str) -> bool {
        saved.unwrap_or_else(|| self.records_deals(id))
    }

    #[must_use]
    pub fn deals_dir(&self) -> Option<&str> {
        self.deals.dir.as_deref()
    }

    /// The bar spec feed `id` declares its tabs open on. A spec that no longer parses
    /// (validation already ran) is logged and treated as undeclared.
    #[must_use]
    pub fn startup_spec_for(&self, id: &str) -> Option<quantick_chart::state::BarConfiguration> {
        let bars = self.feed(id)?.default_bars.as_deref()?;
        match quantick_engine::bar_registry::BUILTIN_BARS.parse(bars) {
            Ok(spec) => Some(spec),
            Err(message) => {
                tracing::warn!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "DEFAULT_BARS_INVALID",
                    feed = %id,
                    spec = %bars,
                    reason = %message,
                    action = "open_factory_default_spec",
                    "feed declares a default_bars that does not parse; ignoring"
                );
                None
            }
        }
    }

    /// The bar spec a tab on feed `id` opens on: its declared `default_bars`,
    /// else the [factory spec](factory_flow_spec).
    #[must_use]
    pub fn opening_spec_for(&self, id: &str) -> quantick_chart::state::BarConfiguration {
        self.startup_spec_for(id).unwrap_or_else(factory_flow_spec)
    }

    /// Data-honesty label for how each print on feed `id` is known, and its hover, or
    /// `None` for true trades and true sides. A recording's note comes first; then a
    /// quote-only venue (`traded_volume` false), since every print there is derived;
    /// then the side note.
    #[must_use]
    pub fn print_note(
        &self,
        id: &str,
        replay: Option<String>,
        traded_volume: bool,
    ) -> Option<(String, Option<String>)> {
        if let Some(note) = replay {
            return Some((note, None));
        }
        if self.provider_of(id).is_some() && !traded_volume {
            let hover = "this venue quotes prices but prints no trades: every candle is built \
                         from one synthetic print per tick, at the mid of bid and ask, carrying \
                         one unit — never a traded size";
            return Some(("prints: quote-derived".to_owned(), Some(hover.to_owned())));
        }
        self.side_note(id).map(|note| (note.to_owned(), None))
    }

    /// Data-honesty label for how feed `id` decides the aggressor side, or `None`
    /// when the venue reports true sides. Shown verbatim on the status bar.
    #[must_use]
    pub fn side_note(&self, id: &str) -> Option<&'static str> {
        match self.provider_of(id)? {
            ProviderKind::Binance
            | ProviderKind::BinanceFutures
            | ProviderKind::Hyperliquid
            | ProviderKind::Plugin => None,
            ProviderKind::MetaTrader => Some(match self.metatrader.side_source {
                Mt5SideSource::TickRule => "side: inferred (tick rule)",
                Mt5SideSource::Flags => "side: broker flags",
            }),
        }
    }

    fn metatrader_feeds_offering(&self, symbol: &str) -> Vec<&str> {
        self.feeds
            .iter()
            .filter(|feed| {
                feed.provider == ProviderKind::MetaTrader
                    && feed.symbols.iter().any(|offered| offered == symbol)
            })
            .map(|feed| feed.id.as_str())
            .collect()
    }

    /// Refuse a MetaTrader port map that would misbehave silently: a key no MetaTrader
    /// feed offers (it would fall back to the shared port), or a symbol two MetaTrader
    /// feeds both offer (both would share one listener).
    fn validate_ports_against_catalog(&self) -> Result<(), StoreError> {
        for symbol in self.metatrader.ports.keys() {
            match self.metatrader_feeds_offering(symbol).as_slice() {
                [] => {
                    return Err(StoreError::invalid(format!(
                        "[metatrader.ports] maps '{symbol}', which no metatrader feed offers; \
                         it would silently fall back to the shared listen_addr port"
                    )));
                }
                [_] => {}
                [first, rest @ ..] => {
                    return Err(StoreError::invalid(format!(
                        "[metatrader.ports] maps '{symbol}', which is offered by {} metatrader \
                         feeds ('{first}' and '{}'); one port cannot carry both",
                        rest.len() + 1,
                        rest.join("', '")
                    )));
                }
            }
        }
        Ok(())
    }

    /// Validate internal consistency: feeds present, unique ids, valid symbols, a
    /// default selection that resolves, and a collision-free MetaTrader port map.
    ///
    /// # Errors
    ///
    /// Returns a human-readable message describing the first problem found.
    pub fn validate(&self) -> Result<(), StoreError> {
        self.metatrader.validate()?;
        self.broker.validate(&self.metatrader)?;
        self.paper.validate()?;
        self.history.validate()?;
        if self.feeds.is_empty() {
            return Err(StoreError::invalid(
                "no feeds configured; add at least one [[feeds]] entry",
            ));
        }
        for (i, feed) in self.feeds.iter().enumerate() {
            if feed.id.trim().is_empty() {
                return Err(StoreError::invalid(format!("feed #{i} has an empty id")));
            }
            match (feed.provider, feed.plugin_id.as_deref()) {
                (ProviderKind::Plugin, Some(plugin_id)) => {
                    quantick_sources::plugin::validate_plugin_id(plugin_id).map_err(|reason| {
                        StoreError::invalid(format!(
                            "feed '{}' has invalid plugin_id: {reason}",
                            feed.id
                        ))
                    })?;
                }
                (ProviderKind::Plugin, None) => {
                    return Err(StoreError::invalid(format!(
                        "feed '{}' uses provider = \"plugin\" and must set plugin_id",
                        feed.id
                    )));
                }
                (_, Some(_)) => {
                    return Err(StoreError::invalid(format!(
                        "feed '{}' sets plugin_id, which is only valid when provider = \"plugin\"",
                        feed.id
                    )));
                }
                (_, None) => {}
            }
            if feed.symbols.is_empty() {
                return Err(StoreError::invalid(format!(
                    "feed '{}' lists no symbols",
                    feed.id
                )));
            }
            // Symbols match the venue's names exactly, so padding is a silent mismatch.
            for symbol in &feed.symbols {
                if !feed.provider.canonical_symbol(symbol) {
                    return Err(StoreError::invalid(format!(
                        "feed '{}' requires {}",
                        feed.id,
                        feed.provider.symbol_grammar()
                    )));
                }
                if symbol.trim().is_empty() {
                    return Err(StoreError::invalid(format!(
                        "feed '{}' lists an empty symbol",
                        feed.id
                    )));
                }
                if symbol.trim() != symbol {
                    return Err(StoreError::invalid(format!(
                        "feed '{}' lists symbol '{symbol}' with surrounding whitespace; \
                         a venue matches its instrument names exactly",
                        feed.id
                    )));
                }
            }
            if self.feeds.iter().filter(|f| f.id == feed.id).count() > 1 {
                return Err(StoreError::invalid(format!(
                    "duplicate feed id '{}'",
                    feed.id
                )));
            }
            // Whether the name resolves is the presets file's business.
            if feed
                .bubble_preset
                .as_ref()
                .is_some_and(|name| name.trim().is_empty())
            {
                return Err(StoreError::invalid(format!(
                    "feed '{}' names an empty bubble_preset",
                    feed.id
                )));
            }
            feed.validate_asset_modes()?;
            feed.validate_asset_aliases()?;
            feed.validate_contract_rolls()?;
            feed.validate_widgets()?;
            feed.validate_costs()?;
            feed.validate_icons()?;
            feed.sync.validate(&feed.id)?;
            let idle_range = 1..=quantick_sources::reconnect::MAX_IDLE_TIMEOUT_SECS;
            if !idle_range.contains(&feed.idle_timeout_secs) {
                return Err(StoreError::invalid(format!(
                    "feed '{}' sets idle_timeout_secs to {} - it must be 1 to {}",
                    feed.id,
                    feed.idle_timeout_secs,
                    idle_range.end()
                )));
            }
            for (symbol, preset) in &feed.symbol_bubble_presets {
                if !feed
                    .symbols
                    .iter()
                    .any(|offered| key_matches(symbol, offered))
                {
                    return Err(StoreError::invalid(format!(
                        "feed '{}' maps a bubble preset for symbol '{symbol}', which matches \
                         none of the symbols it offers",
                        feed.id
                    )));
                }
                if preset.trim().is_empty() {
                    return Err(StoreError::invalid(format!(
                        "feed '{}' names an empty bubble preset for symbol '{symbol}'",
                        feed.id
                    )));
                }
            }
            // An opening spec must be one the live controls could produce.
            if let Some(bars) = &feed.default_bars {
                let spec = quantick_engine::bar_registry::BUILTIN_BARS
                    .parse(bars)
                    .map_err(|message| {
                        StoreError::invalid(format!(
                            "feed '{}' has an invalid default_bars: {message}",
                            feed.id
                        ))
                    })?;
                // A deal bar needs a deal counter only some providers carry.
                if spec.kind().needs_deal_counter() && !feed.provider.may_count_deals() {
                    return Err(StoreError::invalid(format!(
                        "feed '{}' opens on '{bars}', but trades bars need a deal counter and \
                         only MetaTrader feeds carry one",
                        feed.id
                    )));
                }
            }
            if feed.record_deals && !feed.provider.may_count_deals() {
                return Err(StoreError::invalid(format!(
                    "feed '{}' sets record_deals, but only MetaTrader feeds carry a deal \
                     counter to record",
                    feed.id
                )));
            }
        }
        // Needs the catalog validated first.
        self.validate_ports_against_catalog()?;
        let Some(default) = self.feed(&self.default_feed) else {
            return Err(StoreError::invalid(format!(
                "default_feed '{}' is not among the configured feeds",
                self.default_feed
            )));
        };
        if !default.symbols.contains(&self.default_symbol) {
            return Err(StoreError::invalid(format!(
                "default_symbol '{}' is not offered by feed '{}'",
                self.default_symbol, self.default_feed
            )));
        }
        Ok(())
    }
}

/// Where a loaded [`AppConfig`] came from, for logging.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigSource {
    /// An explicit path from the `QUANTICK_CONFIG` environment variable.
    EnvPath(PathBuf),
    /// The conventional [`CONFIG_FILENAME`] in the working directory.
    WorkingDir(PathBuf),
    Embedded,
}

impl std::fmt::Display for ConfigSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConfigSource::EnvPath(p) => write!(f, "{} (QUANTICK_CONFIG)", p.display()),
            ConfigSource::WorkingDir(p) => write!(f, "{}", p.display()),
            ConfigSource::Embedded => write!(f, "<built-in default>"),
        }
    }
}

#[derive(Debug)]
pub enum ConfigError {
    /// The file at the given path could not be read.
    Read { path: PathBuf, message: String },
    /// The TOML could not be parsed.
    Parse {
        source: ConfigSource,
        message: String,
    },
    /// The parsed config failed validation.
    Invalid {
        source: ConfigSource,
        message: String,
    },
}

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConfigError::Read { path, message } => {
                write!(f, "cannot read config '{}': {message}", path.display())
            }
            ConfigError::Parse { source, message } => {
                write!(f, "invalid TOML in config {source}: {message}")
            }
            ConfigError::Invalid { source, message } => {
                write!(f, "config {source} is inconsistent: {message}")
            }
        }
    }
}

impl std::error::Error for ConfigError {}

/// A startup-only feed/symbol override does not resolve against the loaded
/// catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartupSelectionError {
    /// An environment variable could not be represented as UTF-8.
    NonUnicode { variable: &'static str },
    /// The requested feed id is absent from the loaded catalog.
    FeedNotConfigured {
        feed: String,
        available: Vec<String>,
    },
    /// The requested symbol does not belong to the requested feed.
    SymbolNotOffered {
        feed: String,
        symbol: String,
        available: Vec<String>,
    },
}

impl std::fmt::Display for StartupSelectionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StartupSelectionError::NonUnicode { variable } => {
                write!(f, "{variable} is not valid Unicode")
            }
            StartupSelectionError::FeedNotConfigured { feed, available } => write!(
                f,
                "QUANTICK_DEFAULT_FEED='{feed}' is not a configured feed; available feeds: {}",
                available.join(", ")
            ),
            StartupSelectionError::SymbolNotOffered {
                feed,
                symbol,
                available,
            } => write!(
                f,
                "QUANTICK_DEFAULT_SYMBOL='{symbol}' is not offered by feed '{feed}'; available symbols: {}",
                available.join(", ")
            ),
        }
    }
}

impl std::error::Error for StartupSelectionError {}

/// Change only the startup feed/symbol selection. Atomic: neither default changes
/// unless the pair resolves; a feed override alone keeps the configured symbol.
///
/// # Errors
///
/// Returns [`StartupSelectionError`] when the feed is absent or the symbol is
/// not offered by that feed.
pub fn apply_startup_selection(
    config: &mut AppConfig,
    feed_override: Option<&str>,
    symbol_override: Option<&str>,
) -> Result<(), StartupSelectionError> {
    let feed = feed_override.map_or_else(|| config.default_feed.clone(), str::to_owned);
    let symbol = symbol_override.map_or_else(|| config.default_symbol.clone(), str::to_owned);

    let Some(feed_config) = config.feed(&feed) else {
        return Err(StartupSelectionError::FeedNotConfigured {
            feed,
            available: config.feeds.iter().map(|item| item.id.clone()).collect(),
        });
    };
    if !feed_config.symbols.contains(&symbol) {
        return Err(StartupSelectionError::SymbolNotOffered {
            feed,
            symbol,
            available: feed_config.symbols.clone(),
        });
    }

    config.default_feed = feed;
    config.default_symbol = symbol;
    Ok(())
}

/// Parse `text`, fold in the user's added symbols, then validate (additions must
/// pass the same checks).
fn parse(text: &str, source: ConfigSource, added: &AddedSymbols) -> Result<AppConfig, ConfigError> {
    let mut config: AppConfig = toml::from_str(text).map_err(|e| ConfigError::Parse {
        source: source.clone(),
        message: e.to_string(),
    })?;
    config.merge_added_symbols(added);
    config.validate().map_err(|message| ConfigError::Invalid {
        source: source.clone(),
        message: message.to_string(),
    })?;
    Ok(config)
}

/// Parse with the added symbols, falling back to the config alone (with a warning)
/// when the additions make it invalid: an app-written file must never stop the app
/// starting. A config invalid on its own is still a hard error.
fn parse_with_additions(
    text: &str,
    source: ConfigSource,
    added: &AddedSymbols,
    added_path: &Path,
) -> Result<AppConfig, ConfigError> {
    let merged = match parse(text, source.clone(), added) {
        Ok(config) => return Ok(config),
        Err(error) => error,
    };
    let clean = parse(text, source, &AddedSymbols::default())?;
    tracing::warn!(
        target: "quantick::app",
        schema_version = 1_u8,
        event_code = "SYMBOL_CATALOG_REJECTED",
        path = %added_path.display(),
        entries = added.entries().map(|(_, symbols)| symbols.len()).sum::<usize>(),
        feeds = added.entries().count(),
        reason = %merged,
        action = "start_without_added_symbols",
        "the added-symbols file does not fit the current config; ignoring it"
    );
    Ok(clean)
}

/// Load the config from `explicit`, else `quantick.toml` in the working directory,
/// else the embedded default.
///
/// # Errors
///
/// Returns [`ConfigError`] when a present external file cannot be read, parsed or
/// validated. The embedded default is validated in tests.
pub fn load_from(
    explicit: Option<PathBuf>,
    added_path: &Path,
) -> Result<(AppConfig, ConfigSource), ConfigError> {
    let (text, source) = read_config_source(explicit)?;
    let config = parse_config_source(&text, &source, added_path)?;
    Ok((config, source))
}

pub fn parse_config_source(
    text: &str,
    source: &ConfigSource,
    added_path: &Path,
) -> Result<AppConfig, ConfigError> {
    let added = crate::symbols_file::load(added_path);
    parse_with_additions(text, source.clone(), &added, added_path)
}

/// Resolve the launch document once so app-private sections reach only their owner.
pub fn read_config_source(
    explicit: Option<PathBuf>,
) -> Result<(String, ConfigSource), ConfigError> {
    let source = if let Some(path) = explicit {
        ConfigSource::EnvPath(path)
    } else if Path::new(CONFIG_FILENAME).is_file() {
        ConfigSource::WorkingDir(CONFIG_FILENAME.into())
    } else {
        return Ok((EMBEDDED_DEFAULT.to_owned(), ConfigSource::Embedded));
    };
    let path = match &source {
        ConfigSource::EnvPath(path) | ConfigSource::WorkingDir(path) => path,
        ConfigSource::Embedded => return Ok((EMBEDDED_DEFAULT.to_owned(), source)),
    };
    let text = std::fs::read_to_string(path).map_err(|error| ConfigError::Read {
        path: path.clone(),
        message: error.to_string(),
    })?;
    Ok((text, source))
}

#[cfg(test)]
#[path = "config/broker_section_tests.rs"]
mod broker_section_tests;

#[cfg(test)]
#[path = "config/sync_limits_tests.rs"]
mod sync_limits_tests;

#[cfg(test)]
#[path = "config_tests.rs"]
mod config_tests;
