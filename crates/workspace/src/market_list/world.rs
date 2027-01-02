//! What the list is told: the venues and markets the config declares, the
//! tabs the window holds and the markets it closed.

use super::copy::RECENT_CLOSED_LIMIT;
use super::error::OpenChoiceError;
use super::found::SearchExtras;

/// What a venue can do today.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VenueKind {
    Live,
    Replay,
    /// Listed so a trader knows it is coming; never chosen.
    ComingSoon,
}

/// Why a venue's markets cannot stream in this run: its broker's plugin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluginMissing {
    /// Installed and switched off.
    Off,
    NotInstalled,
    /// None answers, and a plugin folder there could not be read.
    Unreadable,
}

impl PluginMissing {
    /// What a row says.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "plugin off",
            Self::NotInstalled | Self::Unreadable => "not installed",
        }
    }
}

/// A venue's missing plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingPlugin {
    /// The installed plugin's name when it is off, else the venue's provider.
    pub plugin: String,
    pub why: PluginMissing,
}

impl MissingPlugin {
    /// What to do about it.
    #[must_use]
    pub fn advice(&self) -> String {
        let name = &self.plugin;
        let state = match self.why {
            PluginMissing::Off => {
                return format!(
                    "Plugin '{name}' is off: turn it on in the plugin list, then restart quantick"
                );
            }
            PluginMissing::NotInstalled => "is not installed",
            PluginMissing::Unreadable => "is not installed, or its folder could not be read",
        };
        format!(
            "The plugin for '{name}' {state}: put its folder in the plugins folder of \
             quantick's data folder, then restart quantick"
        )
    }
}

/// One configured feed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Venue {
    pub feed_id: String,
    pub name: String,
    /// The letter on each row: B, H, 5.
    pub chip: char,
    pub kind: VenueKind,
    /// The bar the feed declares its tabs open on (`default_bars`), as
    /// `kind:size`; `None` when it declares none.
    pub bar: Option<String>,
    /// Whether a market here waits on a terminal bridge before it streams.
    pub bridged: bool,
    /// Why nothing here streams; `None` when it can.
    pub missing: Option<MissingPlugin>,
}

/// One market the config offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogMarket {
    pub feed_id: String,
    pub symbol: String,
    /// The explicit asset key; the only thing rows are grouped by.
    pub asset: String,
    /// Other names the asset is searched by.
    pub aliases: Vec<String>,
    /// Added by the trader, so the trader may take it out again.
    pub user_added: bool,
}

/// One tab the window holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenMarket {
    pub tab_id: u64,
    /// One-based place among the market tabs.
    pub position: usize,
    pub feed_id: String,
    pub symbol: String,
    pub asset: String,
    pub workspace: String,
    /// The flow pane's bar, as `kind:size`.
    pub bar: String,
    /// The context charts' bars, top first: the pane timeframes.
    pub context_bars: Vec<String>,
    pub replay: bool,
    /// Whether a trade has arrived.
    pub streaming: bool,
    pub price: Option<String>,
    pub trades_per_s: Option<u32>,
}

/// A market whose tab was closed, and when.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClosedMarket {
    pub feed_id: String,
    pub symbol: String,
    /// `HH:MM`, as the window's clock reads it.
    pub at: String,
    /// The last price the tab showed.
    pub price: Option<String>,
    /// The bar the tab showed when it closed, as `kind:size`.
    pub bar: String,
    /// The context charts' bars it closed on, top first.
    pub context_bars: Vec<String>,
}

/// The markets closed lately, newest first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecentMarkets {
    closed: Vec<ClosedMarket>,
}

impl RecentMarkets {
    /// Remember a close; a market closed again moves to the front.
    pub fn closed(&mut self, market: ClosedMarket) {
        self.closed
            .retain(|seen| (&seen.feed_id, &seen.symbol) != (&market.feed_id, &market.symbol));
        self.closed.insert(0, market);
        self.closed.truncate(RECENT_CLOSED_LIMIT);
    }

    #[must_use]
    pub fn entries(&self) -> &[ClosedMarket] {
        &self.closed
    }
}

impl Extend<ClosedMarket> for RecentMarkets {
    fn extend<I: IntoIterator<Item = ClosedMarket>>(&mut self, closes: I) {
        closes.into_iter().for_each(|market| self.closed(market));
    }
}

/// Everything the list is built from.
#[derive(Debug, Clone, Copy)]
pub struct MarketWorld<'a> {
    pub venues: &'a [Venue],
    pub markets: &'a [CatalogMarket],
    pub open: &'a [OpenMarket],
    pub recent: &'a RecentMarkets,
    /// The feed whose markets are shown under Start here.
    pub starter_feed: &'a str,
    /// The bar a new tab takes when its market has none of its own: the
    /// active tab's.
    pub inherited_bar: Option<&'a str>,
    pub extras: &'a SearchExtras,
}

/// The same, owned: what the window hands the palette while it is open.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MarketSnapshot {
    pub venues: Vec<Venue>,
    pub markets: Vec<CatalogMarket>,
    pub open: Vec<OpenMarket>,
    pub recent: RecentMarkets,
    pub starter_feed: String,
    /// The Workspace selector's names, Default first.
    pub workspaces: Vec<String>,
    /// See [`MarketWorld::inherited_bar`].
    pub inherited_bar: Option<String>,
    pub extras: SearchExtras,
}

impl MarketSnapshot {
    #[must_use]
    pub fn world(&self) -> MarketWorld<'_> {
        MarketWorld {
            venues: &self.venues,
            markets: &self.markets,
            open: &self.open,
            recent: &self.recent,
            starter_feed: &self.starter_feed,
            inherited_bar: self.inherited_bar.as_deref(),
            extras: &self.extras,
        }
    }

    /// Refuses a workspace with no such name.
    pub fn check_workspace(&self, name: &str) -> Result<(), OpenChoiceError> {
        if self.workspaces.iter().any(|known| known == name) {
            Ok(())
        } else {
            Err(OpenChoiceError::NoSuchWorkspace {
                name: name.to_owned(),
            })
        }
    }
}

pub(super) fn find_market<'a>(
    world: &MarketWorld<'a>,
    feed_id: &str,
    symbol: &str,
) -> Option<&'a CatalogMarket> {
    world
        .markets
        .iter()
        .find(|market| market.feed_id == feed_id && market.symbol == symbol)
}
