//! Feed & asset configuration, loaded from TOML rather than hard-coded: which
//! feeds exist, which provider streams each, their symbols, and
//! what to open on.
//!
//! Resolution order (see `load`): `QUANTICK_CONFIG`, then `quantick.toml` in the
//! working directory, then the embedded default. A present but malformed external
//! file is a hard error, never silently ignored.

use crate::StoreError;
use quantick_engine::bar_registry::definitions::TICK;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use serde::Deserialize;

mod asset_modes;
mod contract_rolls;
mod costs;
mod feed;
mod heat_profiles;
mod icons;
mod loading;
mod market_asset;
mod sections;
mod switches;
mod validate;
mod widgets;
pub use asset_modes::AssetMode;
pub use costs::{CommissionBasis, CostSetup};
pub use feed::{
    BubbleAsset, FeedConfig, SYMBOL_FAMILY_WILDCARD, VENUE_INITIALS_MAX, venue_initials,
};
pub use icons::{AssetIcon, ICON_GLYPH_MAX_CHARS};
pub use loading::{
    ConfigError, ConfigSource, StartupSelectionError, apply_startup_selection, parse_config_source,
    read_config_source,
};
pub use sections::{load_with_private_section, parse_with_private_section};
pub use widgets::{DEFAULT_BIG_TRADE_PRESETS, NotionalKind, WidgetSetup};

use crate::symbols_file::{self, AddedSymbols};
use quantick_sources::history_reach;

// The feed-shaped config lives in `quantick-sources`; re-exported under its old
// names. `Mt5Endpoint` is absent: no caller here names it.
pub use quantick_sources::config::{
    BackfillState, BrokerSettings, FeedCapabilities, HistoryBoundary, METATRADER,
    MetaTraderBrokerSettings, MetaTraderSettings, Mt5SideSource, TapeBackfill, split_host_port,
};

/// The shipped default (`crates/ui-egui/config/feeds.toml`), embedded so the app runs
/// with no external file present.
pub const EMBEDDED_DEFAULT: &str = include_str!("../../ui-egui/config/feeds.toml");

pub const CONFIG_FILENAME: &str = "quantick.toml";

/// [`EMBEDDED_DEFAULT`] parsed and validated, for a test that needs the
/// shipped config as the app would accept it.
#[cfg(any(test, feature = "test-support"))]
#[must_use]
#[allow(
    clippy::expect_used,
    reason = "a compiled-in file, in test builds only"
)]
pub fn embedded() -> AppConfig {
    let source = ConfigSource::Embedded;
    loading::parse(EMBEDDED_DEFAULT, source, &AddedSymbols::default())
        .expect("the shipped config is valid")
}

/// The tick size a flow pane opens on when neither the saved workspace nor the
/// feed's `default_bars` names a spec.
pub const FACTORY_TICK_SIZE: u64 = 50;

#[must_use]
pub fn factory_flow_spec() -> quantick_chart::state::BarConfiguration {
    TICK.of(FACTORY_TICK_SIZE)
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

fn key_matches(key: &str, symbol: &str) -> bool {
    match key.strip_suffix(SYMBOL_FAMILY_WILDCARD) {
        Some(prefix) => !prefix.is_empty() && symbol.starts_with(prefix),
        None => key == symbol,
    }
}

/// The entry of a per-symbol table naming `symbol`: exact key, else longest family.
pub(crate) fn declared<'a, V>(
    table: &'a BTreeMap<String, V>,
    symbol: &str,
) -> Option<(&'a String, &'a V)> {
    table.get_key_value(symbol).or_else(|| {
        table
            .iter()
            .filter(|(key, _)| key_matches(key, symbol))
            .max_by_key(|(key, _)| key.len())
    })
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
    /// Heat profiles this config defines (`[heat_profiles.<name>]`), beside
    /// the built-in ones an asset may also name
    /// ([`quantick_orderflow::HeatColours`]).
    #[serde(default, deserialize_with = "heat_profiles::read_defined")]
    pub heat_profiles: BTreeMap<String, quantick_orderflow::HeatProfile>,
    /// The feed and symbol the file itself opens on, once this launch opens
    /// on another market ([`Self::open_on`]). Never a key of the file.
    #[serde(skip)]
    pub declared_market: Option<(String, String)>,
}

/// `symbols` after the feed's own, without repeats.
fn append_symbols(feed: &mut FeedConfig, symbols: &[String]) {
    for symbol in symbols {
        if !feed.symbols.contains(symbol) {
            feed.symbols.push(symbol.clone());
        }
    }
}

impl AppConfig {
    /// A config opening on `default_feed`/`default_symbol` over `feeds`, every
    /// optional section at its default, as an absent TOML section reads.
    #[must_use]
    pub fn with_feeds(
        default_feed: impl Into<String>,
        default_symbol: impl Into<String>,
        feeds: Vec<FeedConfig>,
    ) -> Self {
        Self {
            default_feed: default_feed.into(),
            default_symbol: default_symbol.into(),
            feeds,
            metatrader: MetaTraderSettings::default(),
            broker: BrokerSettings::default(),
            paper: PaperSettings::default(),
            deals: DealsSettings::default(),
            history: HistorySettings::default(),
            heat_profiles: BTreeMap::new(),
            declared_market: None,
        }
    }

    /// Open this launch on `symbol` of feed `feed_id`, remembering the market
    /// the file declares.
    pub fn open_on(&mut self, feed_id: String, symbol: String) {
        let feed = std::mem::replace(&mut self.default_feed, feed_id);
        let symbol = std::mem::replace(&mut self.default_symbol, symbol);
        self.declared_market.get_or_insert((feed, symbol));
    }

    /// This config as the next launch reads it: opening on the declared market.
    pub(crate) fn as_declared(&self) -> Self {
        let mut declared = self.clone();
        if let Some((feed, symbol)) = declared.declared_market.take() {
            declared.default_feed = feed;
            declared.default_symbol = symbol;
        }
        declared
    }

    #[must_use]
    pub fn feed(&self, id: &str) -> Option<&FeedConfig> {
        self.feeds.iter().find(|f| f.id == id)
    }

    /// The asset `symbol` belongs to in a tab on `feed_id`. The tab's feed decides
    /// first (exact key, else longest pattern); a symbol it offers stops there, on the
    /// feed-wide preset, except an unstyled plugin reuses another feed's declaration.
    /// Otherwise the key another feed declares (exact over pattern,
    /// longer over shorter), else the first offering feed's preset, else the tab
    /// feed's. A key declared on several feeds opens on the first one's preset. A
    /// symbol with an [asset mode](AssetMode) is decided by its offering feed,
    /// with the same plugin fallback; so is one that feed offers undeclared,
    /// when all it declares share a look and have a mode.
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
            Some(feed)
                if offers(feed)
                    && (!feed.is_plugin()
                        || feed.declared_asset(symbol).is_some()
                        || feed.bubble_preset.is_some()) =>
            {
                feed.plain_asset(symbol)
            }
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
        let feeds = self.feeds.iter();
        feeds
            .flat_map(FeedConfig::bubble_presets)
            .cloned()
            .collect()
    }

    /// The looks feed `feed_id` declares for its own assets: its venue's.
    #[must_use]
    pub fn feed_bubble_presets(&self, feed_id: &str) -> std::collections::BTreeSet<String> {
        let feed = self.feeds.iter().find(|feed| feed.id == feed_id);
        (feed.into_iter().flat_map(FeedConfig::bubble_presets))
            .cloned()
            .collect()
    }

    /// Fold the user's added symbols into the catalog, in place.
    ///
    /// Config order first, additions appended, no duplicates. Run *before*
    /// [`Self::validate`] so added symbols pass the same checks. An entry for a
    /// feed not here yet waits for [`Self::load_installed_plugins_from_home`].
    pub fn merge_added_symbols(&mut self, added: &AddedSymbols) {
        for (feed_id, symbols) in added.entries() {
            if let Some(feed) = self.feeds.iter_mut().find(|feed| feed.id == feed_id) {
                append_symbols(feed, symbols);
            }
        }
    }

    /// Fold `added` into the feeds from index `declared` on, which the plugins
    /// brought after the config was read. Symbols that do not validate cost
    /// their own feed's additions and a log line, never the launch.
    fn merge_plugin_additions(&mut self, declared: usize, added: &AddedSymbols) {
        for (feed_id, symbols) in added.entries() {
            let Some(at) = self.feeds.iter().position(|feed| feed.id == feed_id) else {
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
            if at < declared {
                continue;
            }
            let mut merged = self.clone();
            append_symbols(&mut merged.feeds[at], symbols);
            match merged.validate() {
                Ok(()) => *self = merged,
                Err(reason) => tracing::warn!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "SYMBOL_CATALOG_REJECTED",
                    feed = %feed_id,
                    entries = symbols.len(),
                    %reason,
                    action = "start_without_added_symbols",
                    "the symbols added to a plugin's feed do not fit; ignoring them"
                ),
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
    pub fn provider_of(&self, id: &str) -> Option<&str> {
        self.feed(id).map(|f| f.provider.as_str())
    }

    /// Give each enabled [`PluginCapabilityKind::MarketData`] plugin the
    /// feeds it answers for ([`PluginManifest::answers`]; a plugin's own id
    /// before another's feed id) and append those of its offered feeds not
    /// already in [`Self::feeds`], each under its own id as provider. A feed
    /// that declares no `asset_families` takes the manifest's.
    ///
    /// [`PluginCapabilityKind::MarketData`]: quantick_sources::plugin::PluginCapabilityKind
    /// [`PluginManifest::answers`]: quantick_sources::plugin::PluginManifest::answers
    pub fn register_installed_plugins(&mut self, registry: &crate::plugins::PluginRegistry) {
        use quantick_sources::plugin::PluginCapabilityKind;

        let mut market = registry.enabled_manifests();
        market.retain(|(one, _)| one.capabilities.contains(&PluginCapabilityKind::MarketData));
        let answering = |id: &str| {
            let own = market.iter().find(|(one, _)| one.id == id);
            own.or_else(|| market.iter().find(|(one, _)| one.answers(id)))
                .map(|(one, _)| one.id.as_str())
        };
        for (manifest, _) in &market {
            let ours = Some(manifest.id.as_str());
            let facts = Arc::new(manifest.clone());
            for feed in &mut self.feeds {
                if answering(&feed.provider) != ours {
                    continue;
                }
                if feed.asset_families.is_empty() {
                    feed.asset_families.clone_from(&manifest.asset_families);
                }
                feed.installed.get_or_insert_with(|| Arc::clone(&facts));
            }
            for offered in manifest.offered_feeds() {
                if self.feed(&offered.id).is_some() || answering(&offered.id) != ours {
                    continue;
                }
                let symbols: Vec<&str> = offered.symbols.iter().map(String::as_str).collect();
                let mut feed = FeedConfig::new(&offered.id, &offered.name, &offered.id, &symbols);
                let short_name = offered.short_name.as_ref();
                feed.short_name = Some(short_name.unwrap_or(&manifest.short_name).clone());
                feed.installed = Some(Arc::clone(&facts));
                feed.asset_families.clone_from(&manifest.asset_families);
                self.feeds.push(feed);
            }
        }
        loading::redirect_declared_looks(self);
    }

    /// Discover enabled plugins under `<home>/plugins`, register them into
    /// [`Self::feeds`] with the symbols the user added to them, take out what
    /// is switched off, and return their `(manifest, install_dir)` pairs for
    /// the feed host.
    #[must_use]
    pub fn load_installed_plugins_from_home(
        &mut self,
        home: Option<PathBuf>,
    ) -> Vec<(quantick_sources::plugin::PluginManifest, PathBuf)> {
        let Some(home) = home else {
            // What ships still loads, on, with nothing read or kept.
            let shipped = crate::plugins::PluginRegistry::shipped();
            self.register_installed_plugins(&shipped);
            return shipped.enabled_manifests();
        };
        let root = home.join("plugins");
        crate::plugins::set_root(&root);
        crate::plugins::take_baseline(&root);
        let registry = crate::plugins::PluginRegistry::discover(&root);
        let off = registry.installed().iter().filter(|one| !one.enabled);
        quantick_sources::plugin::note_off_plugins(off.map(|one| &one.manifest));
        let declared = self.feeds.len();
        self.register_installed_plugins(&registry);
        let (declared, said) = self.apply_switches(&registry, declared);
        registry.report(said);
        let added = symbols_file::load(&home.join(symbols_file::SYMBOLS_FILE));
        self.merge_plugin_additions(declared, &added);
        registry.enabled_manifests()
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
        // Nothing is known of a feed whose plugin is absent, so nothing is said.
        if self
            .feed(id)
            .is_some_and(|feed| !feed.is_plugin() || feed.installed.is_some())
            && !traded_volume
        {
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
        let metatrader = self.feed(id)?.is_metatrader();
        metatrader.then_some(match self.metatrader.side_source {
            Mt5SideSource::TickRule => "side: inferred (tick rule)",
            Mt5SideSource::Flags => "side: broker flags",
        })
    }
}

#[cfg(test)]
#[path = "config/broker_section_tests.rs"]
mod broker_section_tests;

#[cfg(test)]
#[path = "config/sync_limits_tests.rs"]
mod sync_limits_tests;

#[cfg(test)]
#[path = "config_tests.rs"]
pub(crate) mod config_tests;

#[cfg(test)]
#[path = "config/provider_facts_tests.rs"]
mod provider_facts_tests;
