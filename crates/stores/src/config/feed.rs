//! One feed as the config declares it: idle timeout and per-symbol bubble assets.

use std::collections::BTreeMap;
use std::sync::Arc;

use quantick_sources::config::{
    CONFIG_PROVIDERS, PLUGIN_PROVIDER, built_in_providers, provider_manifest,
};
use quantick_sources::plugin::{PluginManifest, validate_plugin_id};
use serde::Deserialize;

use super::{AssetIcon, AssetMode, CostSetup, DeclaredLayout, METATRADER, WidgetSetup, declared};

/// One feed as the config declares it. `remote = "Self"` makes the derive an
/// inherent function, so the `Deserialize` impl can keep the declared list.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(remote = "Self")]
pub struct FeedConfig {
    /// Stable identifier, referenced by [`AppConfig::default_feed`](super::AppConfig::default_feed) (unique).
    pub id: String,
    pub name: String,
    /// The provider's id: a built-in one's, or an installed plugin's.
    #[serde(deserialize_with = "configured_provider")]
    pub provider: String,
    /// The config key naming the plugin of `provider = "plugin"`. It is read
    /// into [`provider`](Self::provider), so one left here is a refusal.
    #[serde(default)]
    pub plugin_id: Option<String>,
    /// Assets offered for this feed; the first is used as a fallback when the
    /// current symbol is not valid for a newly selected feed.
    pub symbols: Vec<String>,
    /// Bubble preset applied when this feed is selected, by name. Absent, the look
    /// its declared symbols share, else the active one. An unknown name is reported and ignored.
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
    /// Per-asset heat profiles, keyed like [`symbol_bubble_presets`](Self::symbol_bubble_presets):
    /// the name of the profile ([`quantick_orderflow::HeatProfile`]) the asset's book reads in.
    /// Absent, the default profile.
    #[serde(default)]
    pub symbol_heat_profiles: BTreeMap<String, String>,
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
    /// `tick:50`, `imbalance:volume:500`, ...; see `quantick_engine::bar_registry::BarRegistry::parse`).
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
    /// reads the name's initials ([`AppConfig::feed_code`](super::AppConfig::feed_code)).
    #[serde(default)]
    pub short_name: Option<String>,
    /// How far behind this feed a chart may fall before new entries pause:
    /// `sync = { max_latency_ms = 500, max_tape_age_ms = 5000 }`, either key
    /// optional. Absent, those defaults.
    #[serde(default)]
    pub sync: quantick_sources::sync::SyncLimits,
    /// Seconds a websocket venue's trade stream, or Binance's book stream,
    /// may deliver no frame at all before it is dropped and reconnected, 1 to
    /// [`MAX_IDLE_TIMEOUT_SECS`](quantick_sources::reconnect::MAX_IDLE_TIMEOUT_SECS).
    /// Absent, [`DEFAULT_IDLE_TIMEOUT_SECS`](quantick_sources::reconnect::DEFAULT_IDLE_TIMEOUT_SECS).
    #[serde(default = "default_idle_timeout_secs")]
    pub idle_timeout_secs: u64,
    /// The symbols the config itself lists, kept apart before the sidecar's
    /// additions merge into [`symbols`](Self::symbols): what [`Self::ships`]
    /// answers. Never a key of the file: a declaration fills it.
    #[serde(skip)]
    pub shipped_symbols: Vec<String>,
    /// The manifest of the installed plugin that offers this feed. Never a key
    /// of the file.
    #[serde(skip)]
    pub installed: Option<Arc<PluginManifest>>,
}

impl<'de> Deserialize<'de> for FeedConfig {
    /// The feed as the config declares it, its own symbol list kept as
    /// [`FeedConfig::shipped_symbols`] before any sidecar addition merges in.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let mut feed = Self::deserialize(deserializer)?;
        feed.shipped_symbols.clone_from(&feed.symbols);
        // `provider = "plugin"` with `plugin_id = "x"` reads as provider `x`.
        // A pair validation refuses stays as written, for it to name.
        if feed.provider == PLUGIN_PROVIDER
            && let Some(id) = (feed.plugin_id)
                .take_if(|id| *id != PLUGIN_PROVIDER && validate_plugin_id(id).is_ok())
        {
            feed.provider = id;
        }
        Ok(feed)
    }
}

/// A config's `provider`: one of [`CONFIG_PROVIDERS`].
fn configured_provider<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let name = String::deserialize(deserializer)?;
    if CONFIG_PROVIDERS.contains(&name.as_str()) {
        Ok(name)
    } else {
        Err(serde::de::Error::unknown_variant(&name, &CONFIG_PROVIDERS))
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

impl FeedConfig {
    /// Every look this feed declares, for all its symbols or for one.
    pub fn bubble_presets(&self) -> impl Iterator<Item = &String> {
        (self.bubble_preset.iter()).chain(self.symbol_bubble_presets.values())
    }

    /// The feed a declaration naming only these four keys reads as: every
    /// other key at its default.
    #[must_use]
    pub fn new(id: &str, name: &str, provider: &str, symbols: &[&str]) -> Self {
        Self {
            id: id.to_owned(),
            name: name.to_owned(),
            provider: provider.to_owned(),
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
            symbol_heat_profiles: BTreeMap::new(),
            contract_rolls: BTreeMap::new(),
            default_layout: None,
            default_bars: None,
            record_deals: false,
            short_name: None,
            sync: quantick_sources::sync::SyncLimits::default(),
            idle_timeout_secs: default_idle_timeout_secs(),
            shipped_symbols: symbols.iter().map(|symbol| (*symbol).to_owned()).collect(),
            installed: None,
        }
    }

    /// Whether the provider is MetaTrader, which has rules of its own.
    #[must_use]
    pub fn is_metatrader(&self) -> bool {
        self.provider == METATRADER
    }

    /// Whether the feed is a plugin's: its provider is none a config names by
    /// itself.
    pub(super) fn is_plugin(&self) -> bool {
        !CONFIG_PROVIDERS.contains(&self.provider.as_str()) || self.provider == PLUGIN_PROVIDER
    }

    /// Whether no plugin, installed or built in, answers this feed's provider.
    pub(super) fn unanswered(&self) -> bool {
        self.installed.is_none()
            && !(built_in_providers().iter()).any(|built| built.id == self.provider)
    }

    /// What quantick knows of this feed's provider: the installed plugin's
    /// manifest, else what is built in about its id.
    #[must_use]
    pub fn manifest(&self) -> &PluginManifest {
        (self.installed.as_deref()).unwrap_or_else(|| provider_manifest(&self.provider))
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
    /// symbol alone on the feed-wide declaration, or, offered here, on the one
    /// look every declared symbol of the feed shares.
    #[must_use]
    pub fn bubble_asset(&self, symbol: &str) -> BubbleAsset {
        self.mode_asset(symbol)
            .or_else(|| self.like_the_declared(symbol))
            .unwrap_or_else(|| self.plain_asset(symbol))
    }

    /// [`Self::bubble_asset`] as it reads with no mode switched on.
    pub(super) fn plain_asset(&self, symbol: &str) -> BubbleAsset {
        self.declared_asset(symbol).unwrap_or_else(|| BubbleAsset {
            key: symbol.to_owned(),
            preset: self.bubble_preset.clone(),
            mode: None,
        })
    }

    pub(super) fn declared_asset(&self, symbol: &str) -> Option<BubbleAsset> {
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
