//! Open a market, show its palette, list what it lists, and add a market to
//! its venue or take an added one back out. The palette's Enter and Delete
//! and the calls go through [`open`], [`add`], [`remove`] and [`settle`]
//! here, over the headless market list, so the two doors cannot decide
//! differently. Each call is a [`Call`] over a host that lends the
//! [`MarketPalette`] family; the window lends primitives only.
use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec, dock_call, write_failed};
use crate::contract_roll::MarketError;
use crate::lend::{Family, Lend};
use crate::market_tab::MarketTabHost;
use crate::market_windows::{
    NativeWindowHost, SELECT_CAPABILITY_ID, SelectInput, TabOperationResult,
};
use crate::owner_fault::OwnerFault;
use crate::workspace_book::Workspaces;
use quantick_control::error::ControlError;
use quantick_control::registry::RegistryError;
use quantick_control::wire::WireU64;
use quantick_control_host::actions::{ActionRegistry, ReplayTrace};
use quantick_control_wire::command::{CommandId, Invoke};
use quantick_control_wire::home_tab::{HOME_LEAVE_CAPABILITY_ID, HomeLeaveInput, HomeLeaveResult};
use quantick_control_wire::market_palette::{
    CATALOG_ADD, CATALOG_ADD_COMMAND, CATALOG_REMOVE, CATALOG_REMOVE_COMMAND,
    CATALOG_WRITE_FAILED_CODE, CATALOG_WRITES_REFUSED_CODE, CatalogAddInput, CatalogAddResult,
    CatalogRemoveInput, CatalogRemoveResult, MARKET_LIST, MARKET_OPEN, MARKET_PALETTE_OPEN,
    MAX_LISTED_MARKETS, MarketKind, MarketListGroup, MarketListInput, MarketListResult,
    MarketListRow, MarketListStatus, MarketOpenInput, MarketOpenResult, MarketPaletteOpenInput,
    MarketPaletteOpenResult, MarketPluginMissing, OPEN_COMMAND, PALETTE_OPENED_EVENT_KIND,
};
use quantick_engine::bar_registry::{BUILTIN_BARS, BarConfiguration};
use quantick_operability::{Mapping, Source, UiBehaviour};
use quantick_stores::market_list::{
    COMMAND_PREFIX, MarketListing, MarketRow, MarketSnapshot, MarketStatus, OpenChoice,
    PaletteIntent, SwitchTarget, VenueKind, focus_target, focus_toast, list_markets, open_toast,
    tab_refusal,
};
use quantick_stores::symbol_catalog::{CatalogRefusal, SymbolCatalog};
use quantick_workspace::market_list::{PluginMissing, SearchExtras};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;

/// The new tab's id, or why it did not open.
pub type TabOpening = Result<u64, OwnerFault>;

/// The palette's owners, built from what the window lends for one call.
pub trait MarketPaletteOwner {
    /// What "Open a market" lists now: the config's markets and the open tabs.
    fn listed_markets(&self) -> MarketSnapshot;
    /// The open tabs, as an open, a focus or a bar change moves them.
    fn market_tabs(&mut self) -> Box<dyn MarketTabs + '_>;
    /// Each feed's symbol list, which an add or a removal edits.
    fn market_catalog(&mut self) -> SymbolCatalog<'_>;
    /// Show the palette on `query`, switching `target`'s tab when there is one.
    fn show_market_palette(&mut self, query: &str, target: Option<SwitchTarget>);
    /// What the plugins say of `query` now, never waiting; `by_call` asks at
    /// once. A host with no plugins says nothing.
    fn search_markets(&mut self, _query: &str, _by_call: bool) -> SearchExtras {
        SearchExtras::NONE
    }
}

/// The palette family: every call borrows the window's [`MarketPaletteOwner`].
pub struct MarketPalette;

impl Family for MarketPalette {
    type Lent<'a> = Box<dyn MarketPaletteOwner + 'a>;
}

/// Lent calls that are themselves the owner convert as they are.
impl<'a, T: MarketPaletteOwner + 'a> From<T> for Box<dyn MarketPaletteOwner + 'a> {
    fn from(owner: T) -> Self {
        Box::new(owner)
    }
}

/// The markets listed now.
pub fn listed_markets<H: Lend<MarketPalette> + ?Sized>(app: &mut H) -> MarketSnapshot {
    app.lend().listed_markets()
}

/// The open tabs as the palette moves them, lent for one call.
pub trait MarketTabs {
    /// Bring the tab at this zero-based place forward, off Home.
    fn focus_tab(&mut self, index: usize);
    /// Open a tab on the choice's market, on `bar` (none: the one any new
    /// tab takes), joining the choice's workspace ([`OpenChoice::arrival`]),
    /// and answer its id; a background choice keeps the tab on screen.
    fn open_tab(&mut self, choice: &OpenChoice, bar: Option<BarConfiguration>) -> TabOpening;
    /// Put tab `tab`'s flow pane on `bar`, as its bars menu does.
    fn set_flow_bar(&mut self, tab: u64, bar: BarConfiguration) -> Result<(), OwnerFault>;
}

/// Show the palette on `query`; with `switch`, in switch mode on the active
/// tab, which a recording refuses.
///
/// # Errors
/// The active tab is a recording and `switch` asked for its market.
pub fn show<H: MarketTabHost + Lend<MarketPalette> + ?Sized>(
    app: &mut H,
    query: &str,
    switch: bool,
) -> Result<(), ControlError> {
    let target = switch.then(|| crate::market_switch::target(app));
    let target = target.transpose().map_err(crate::invalid)?;
    app.lend().show_market_palette(query, target);
    Ok(())
}

/// What an open did: the choice as checked, the tab, and its place when an
/// open tab was focused instead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opened {
    pub choice: OpenChoice,
    pub tab: u64,
    pub focused: Option<usize>,
}

/// Open `asked`, or focus the tab that already shows it on that bar and
/// workspace. Refuses a bar that does not parse, a market the config does
/// not offer and an unknown workspace before anything opens.
///
/// # Errors
/// The reason, in the trader's words.
fn open<H: Lend<MarketPalette> + ?Sized>(
    app: &mut H,
    asked: &OpenChoice,
) -> Result<Opened, MarketError> {
    let named = named_bar(asked)?;
    let snapshot = listed_markets(app);
    let choice = snapshot
        .choice(
            (asked.feed_id.as_str(), asked.symbol.as_str()),
            named.map(|spec| spec.to_config_string()),
            Some(asked.workspace.clone()),
            asked.background,
        )
        .map_err(|error| MarketError::owner(error.to_string()))?;
    let (feed, symbol) = (choice.feed_id.as_str(), choice.symbol.as_str());
    if let Some(tab) = focus_target(&snapshot.open, feed, symbol, &choice.bar, &choice.workspace) {
        app.lend().market_tabs().focus_tab(tab.position - 1);
        let (tab, focused) = (tab.tab_id, Some(tab.position));
        return Ok(Opened {
            choice,
            tab,
            focused,
        });
    }
    let bar = named_bar(&choice)?;
    let tab = app.lend().market_tabs().open_tab(&choice, bar)?;
    let mut palette = app.lend();
    let opened = (choice.feed_id.as_str(), choice.symbol.as_str());
    palette.market_catalog().remember_opened(opened.0, opened.1);
    drop(palette);
    Ok(Opened {
        choice,
        tab,
        focused: None,
    })
}

/// The bar `asked` names, parsed; `None` when it leaves the bar to the new
/// tab ([`OpenChoice::inherit_bar`]).
fn named_bar(asked: &OpenChoice) -> Result<Option<BarConfiguration>, MarketError> {
    if asked.inherit_bar {
        return Ok(None);
    }
    let spec = BUILTIN_BARS.parse(&asked.bar);
    spec.map(Some).map_err(|error| MarketError::BadBar {
        bar: asked.bar.clone(),
        reason: error.to_string(),
    })
}

/// `home.leave` in the palette's own window, then `layout.market_tab.select`
/// on tab `tab_id` in the window that holds it; answers the toast. A tab its
/// window already shows is not selected again: the select would take that
/// window off its Home, which this click leaves alone.
fn focus_by_hand<H: Lend<MarketPalette> + NativeWindowHost + ?Sized>(
    app: &mut H,
    tab_id: u64,
    symbol: &str,
    run: RunByHand<'_, H>,
) -> Result<String, MarketError> {
    let closed = || MarketError::TabShowingClosed {
        symbol: symbol.to_owned(),
    };
    let listed = listed_markets(app);
    let tab = listed.open.iter().find(|tab| tab.tab_id == tab_id);
    let position = tab.ok_or_else(closed)?.position;
    let tab_id = WireU64::new(tab_id);
    let (window, _, shown) = app.market_windows().tab_location(tab_id);
    let window_id = window.ok_or_else(closed)?;
    // First, while the palette's window is still the one on screen.
    let leave = CommandId::new(HOME_LEAVE_CAPABILITY_ID);
    let _: HomeLeaveResult = by_hand(app, run, leave, &HomeLeaveInput {})?;
    if !shown {
        let asked = SelectInput { tab_id, window_id };
        let select = CommandId::new(SELECT_CAPABILITY_ID);
        let _: TabOperationResult = by_hand(app, run, select, &asked)?;
    }
    Ok(focus_toast(symbol, position))
}

/// Take a symbol the trader added out of its feed's list, unless the catalog
/// refuses (its rule, asked first) or a tab is showing it.
///
/// # Errors
/// The refusal, or the sidecar write the catalog could not make.
fn remove<H: Lend<MarketPalette> + ?Sized>(
    app: &mut H,
    feed: &str,
    symbol: &str,
) -> Result<(), CatalogRefusal> {
    let mut palette = app.lend();
    let check = palette.market_catalog().check_remove(feed, symbol);
    check.map_err(|error| CatalogRefusal::Rule(error.to_string()))?;
    if let Some(reason) = tab_refusal(&palette.listed_markets().open, feed, symbol) {
        return Err(CatalogRefusal::Rule(reason));
    }
    palette.market_catalog().remove(feed, symbol)
}

/// Put `symbol` in feed `feed`'s list and the added-symbols file, unless the
/// catalog refuses it; nothing is written then.
///
/// # Errors
/// The catalog's refusal, or its failed sidecar write.
fn add<H: Lend<MarketPalette> + ?Sized>(
    app: &mut H,
    feed: &str,
    symbol: &str,
) -> Result<(), CatalogRefusal> {
    app.lend().market_catalog().add(feed, symbol)
}

/// A catalog refusal as a call answers it, never a plain ok, as the edit is
/// Durable: a sidecar write that did not land is retryable
/// `control.capability_unavailable` with [`CATALOG_WRITE_FAILED_CODE`]; a
/// session that writes no store is the same refusal with
/// [`CATALOG_WRITES_REFUSED_CODE`], not retryable.
fn catalog_refusal(refusal: CatalogRefusal) -> ControlError {
    match refusal {
        CatalogRefusal::Rule(reason) => ControlError::invalid_request(reason),
        CatalogRefusal::WriteFailed(reason) => write_failed(CATALOG_WRITE_FAILED_CODE, reason),
        CatalogRefusal::WritesRefused(reason) => ControlError {
            retryable: false,
            ..write_failed(CATALOG_WRITES_REFUSED_CODE, reason)
        },
    }
}

/// The host's own registry, running one named call as the trader's hand.
pub type RunByHand<'a, H> = &'a mut dyn FnMut(&mut H, Invoke) -> Result<Value, ControlError>;

/// `command` through `run`, its answer decoded.
pub(crate) fn by_hand<H: ?Sized, I: Serialize, R: DeserializeOwned>(
    app: &mut H,
    run: RunByHand<'_, H>,
    command: CommandId<I>,
    input: &I,
) -> Result<R, MarketError> {
    let answer = run(app, Invoke::new(command, input)).map_err(MarketError::control)?;
    serde_json::from_value(answer).map_err(|error| MarketError::owner(error.to_string()))
}

/// Do what the palette asked: `Some(toast)` when it opened something and
/// closes, `None` when it stays open. Every act is its calls, sent through
/// `run`, but the roll: no call says exactly that, so it runs on its owner.
///
/// # Errors
/// The refusal the palette shows under its field.
pub fn settle<
    H: MarketTabHost + NativeWindowHost + Lend<MarketPalette> + Lend<Workspaces> + ?Sized,
>(
    app: &mut H,
    intent: PaletteIntent,
    run: RunByHand<'_, H>,
) -> Result<Option<String>, MarketError> {
    let choice = match intent {
        PaletteIntent::Open(choice) => choice,
        // Everything the open could refuse, before the catalog changes: a
        // refused add adds nothing.
        PaletteIntent::Add(choice) => {
            named_bar(&choice)?;
            (listed_markets(app).check_workspace(&choice.workspace))
                .map_err(|error| MarketError::owner(error.to_string()))?;
            let added = CatalogAddInput {
                feed: choice.feed_id.clone(),
                symbol: choice.symbol.clone(),
            };
            let _: CatalogAddResult = by_hand(app, run, CATALOG_ADD_COMMAND, &added)?;
            choice
        }
        PaletteIntent::Focus { tab_id, symbol } => {
            return focus_by_hand(app, tab_id, &symbol, run).map(Some);
        }
        PaletteIntent::Remove { feed_id, symbol } => {
            let feed = feed_id;
            let removed = CatalogRemoveInput { feed, symbol };
            let _: CatalogRemoveResult = by_hand(app, run, CATALOG_REMOVE_COMMAND, &removed)?;
            return Ok(None);
        }
        PaletteIntent::Switch(choice) => {
            let opened = (choice.feed_id.clone(), choice.symbol.clone());
            let toast = crate::market_switch::switch(app, &choice, run)?;
            let mut palette = Lend::<MarketPalette>::lend(app);
            palette
                .market_catalog()
                .remember_opened(&opened.0, &opened.1);
            return Ok(Some(toast));
        }
        PaletteIntent::Roll {
            tab_id,
            from_symbol,
        } => return crate::market_switch::roll(app, tab_id, &from_symbol).map(Some),
    };
    open_by_hand(app, choice, run).map(Some)
}

/// `market.open` on the row's `choice`; answers the toast. The bar is asked
/// first, so its refusal comes before the market's.
fn open_by_hand<H: Lend<MarketPalette> + ?Sized>(
    app: &mut H,
    choice: OpenChoice,
    run: RunByHand<'_, H>,
) -> Result<String, MarketError> {
    named_bar(&choice)?;
    let asked = MarketOpenInput {
        feed: choice.feed_id.clone(),
        symbol: choice.symbol.clone(),
        bar: (!choice.inherit_bar).then(|| choice.bar.clone()),
        workspace: Some(choice.workspace.clone()),
        background: choice.background,
    };
    let opened: MarketOpenResult = by_hand(app, run, OPEN_COMMAND, &asked)?;
    // The answer says which tab came forward; its place is on the strip.
    let focused = (opened.focused)
        .then(|| listed_markets(app))
        .and_then(|listed| {
            let mut open = listed.open.iter();
            open.find(|tab| tab.tab_id == opened.tab_id.get())
                .map(|tab| tab.position)
        });
    let shown = OpenChoice {
        bar: opened.bar,
        ..choice
    };
    Ok(open_toast(&shown, focused))
}

/// Outside the replay trace: a recorded call must not open tabs or edit the
/// venue lists when a session re-runs. Each call docks under the id a
/// surface invokes it by.
///
/// # Errors
/// A capability is already docked.
pub fn register<H: MarketTabHost + Lend<MarketPalette> + ?Sized, A: JournalAccess>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    dock_call::<MarketOpenInput, H, A>(registry)?;
    dock_call::<MarketPaletteOpenInput, H, A>(registry)?;
    dock_call::<CatalogRemoveInput, H, A>(registry)?;
    dock_call::<CatalogAddInput, H, A>(registry)?;
    dock_call::<MarketListInput, H, A>(registry)
}

/// `market.open`: open a market, or focus the tab that shows it so.
impl<H: Lend<MarketPalette> + ?Sized> Call<H> for MarketOpenInput {
    type Input = Self;
    type Answer = MarketOpenResult;

    const SPEC: CallSpec = CallSpec::untraced(MARKET_OPEN);

    fn run<A: JournalAccess>(
        request: Self,
        app: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<MarketOpenResult, ControlError> {
        let market = (request.feed.as_str(), request.symbol.as_str());
        let asked = (listed_markets(app))
            .choice(market, request.bar, request.workspace, request.background)
            .map_err(|error| ControlError::invalid_request(error.to_string()))?;
        let Opened {
            choice,
            tab,
            focused,
        } = open(app, &asked).map_err(crate::invalid)?;
        Ok(MarketOpenResult {
            tab_id: WireU64::new(tab),
            focused: focused.is_some(),
            feed: choice.feed_id,
            symbol: choice.symbol,
            bar: choice.bar,
            workspace: choice.workspace,
            background: choice.background,
        })
    }
}

/// `market.palette.open`: show the palette, journaling that it came up with
/// its query and mode.
impl<H: MarketTabHost + Lend<MarketPalette> + ?Sized> Call<H> for MarketPaletteOpenInput {
    type Input = Self;
    type Answer = MarketPaletteOpenResult;

    const SPEC: CallSpec = CallSpec {
        event: Some(PALETTE_OPENED_EVENT_KIND),
        replay: ReplayTrace::Excluded,
        ..CallSpec::untraced(MARKET_PALETTE_OPEN)
    };

    fn run<A: JournalAccess>(
        Self { query, switch }: Self,
        app: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<MarketPaletteOpenResult, ControlError> {
        show(app, &query, switch)?;
        Ok(MarketPaletteOpenResult { query, switch })
    }
}

/// `catalog.remove`: take a market the trader added back out.
impl<H: Lend<MarketPalette> + ?Sized> Call<H> for CatalogRemoveInput {
    type Input = Self;
    type Answer = CatalogRemoveResult;

    const SPEC: CallSpec = CallSpec::untraced(CATALOG_REMOVE);

    fn run<A: JournalAccess>(
        Self { feed, symbol }: Self,
        app: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<CatalogRemoveResult, ControlError> {
        remove(app, &feed, &symbol).map_err(catalog_refusal)?;
        Ok(CatalogRemoveResult { feed, symbol })
    }
}

/// `catalog.add`: put a symbol in its venue's list.
impl<H: Lend<MarketPalette> + ?Sized> Call<H> for CatalogAddInput {
    type Input = Self;
    type Answer = CatalogAddResult;

    const SPEC: CallSpec = CallSpec::untraced(CATALOG_ADD);

    fn run<A: JournalAccess>(
        Self { feed, symbol }: Self,
        app: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<CatalogAddResult, ControlError> {
        add(app, &feed, &symbol).map_err(catalog_refusal)?;
        Ok(CatalogAddResult { feed, symbol })
    }
}

/// `market.list`: the palette's list for a query.
impl<H: Lend<MarketPalette> + ?Sized> Call<H> for MarketListInput {
    type Input = Self;
    type Answer = MarketListResult;

    const SPEC: CallSpec = CallSpec::untraced(MARKET_LIST);

    fn run<A: JournalAccess>(
        Self { query, search }: Self,
        app: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<MarketListResult, ControlError> {
        if query.trim_start().starts_with(COMMAND_PREFIX) {
            return Err(ControlError::invalid_request(
                "a query starting with > lists the palette's commands, not markets",
            ));
        }
        let mut snapshot = listed_markets(app);
        if search {
            let opened = std::mem::take(&mut snapshot.extras.opened);
            snapshot.extras = app.lend().search_markets(&query, true);
            snapshot.extras.opened = opened;
        }
        let listing = list_markets(&snapshot.world(), &query);
        Ok(listed(&listing, search))
    }
}

/// `listing` on the wire, its first [`MAX_LISTED_MARKETS`] rows in order.
/// With `headings`, a group with no row stays: its heading says where a plugin
/// stands.
fn listed(listing: &MarketListing, headings: bool) -> MarketListResult {
    let row_count = listing.rows().count();
    let mut room = MAX_LISTED_MARKETS;
    let groups = (listing.groups.iter())
        .map(|group| {
            let rows: Vec<MarketListRow> = group.rows.iter().take(room).map(listed_row).collect();
            room -= rows.len();
            MarketListGroup {
                heading: group.heading.clone(),
                rows,
            }
        })
        .filter(|group| headings || !group.rows.is_empty())
        .collect();
    MarketListResult {
        groups,
        inherited_bar: listing.inherited_bar.clone(),
        row_count: WireU64::new(row_count as u64),
        truncated: row_count > MAX_LISTED_MARKETS,
    }
}

fn listed_row(row: &MarketRow) -> MarketListRow {
    MarketListRow {
        feed: row.feed_id.clone(),
        venue: row.venue.clone(),
        symbol: row.symbol.clone(),
        asset: row.asset.clone(),
        kind: match row.kind {
            VenueKind::Live => MarketKind::Live,
            VenueKind::Replay => MarketKind::Replay,
            VenueKind::ComingSoon => MarketKind::ComingSoon,
        },
        user_added: row.user_added,
        status: match &row.status {
            MarketStatus::Live => MarketListStatus::Live,
            MarketStatus::OpenTab(tab) => MarketListStatus::OpenTab {
                tab: u32::try_from(*tab).unwrap_or(u32::MAX),
            },
            MarketStatus::WaitingForBridge => MarketListStatus::WaitingForBridge,
            MarketStatus::Closed(at) => MarketListStatus::Closed { at: at.clone() },
            MarketStatus::Replay => MarketListStatus::Replay,
            MarketStatus::ComingSoon => MarketListStatus::ComingSoon,
            // `plugin_missing` says it; the states are a released contract.
            MarketStatus::Missing(_) => MarketListStatus::Live,
            MarketStatus::Add | MarketStatus::Found(_) | MarketStatus::Ask(_) => {
                MarketListStatus::Add
            }
            // As `Missing` above: `plugin_missing` says why.
            MarketStatus::Unserved(_) => MarketListStatus::Add,
            MarketStatus::ThisTab => MarketListStatus::ThisTab,
            MarketStatus::Roll { from, refused } => MarketListStatus::Roll {
                from: from.clone(),
                refused: *refused,
            },
        },
        plugin_missing: row.missing.as_ref().map(|missing| match missing.why {
            PluginMissing::Off => MarketPluginMissing::PluginOff,
            PluginMissing::NotInstalled | PluginMissing::Unreadable => {
                MarketPluginMissing::NotInstalled
            }
        }),
        bar: row.bar.clone(),
        context_bars: row.context_bars.clone(),
        description: match &row.status {
            MarketStatus::Found(description) => Some(description.clone()),
            _ => None,
        },
    }
}

/// UI behaviours this module performs; joined into the matrix by the manifest's `ui: BEHAVIOURS`.
pub const BEHAVIOURS: &[UiBehaviour] = &[
    UiBehaviour {
        id: "tab.market.open",
        title: "Open the Open a market palette",
        keys: &[
            (Source::TabAction, "New"),
            (Source::Hotkey, "NEW_TAB_SHORTCUT"),
        ],
        mapping: Mapping::Capabilities(&["market.palette.open"]),
    },
    UiBehaviour {
        id: "market.palette.choose",
        title: "Open or focus the market chosen in the palette",
        keys: &[],
        mapping: Mapping::Capabilities(&["market.open", "home.leave", "layout.market_tab.select"]),
    },
    UiBehaviour {
        id: "market.palette.add",
        title: "Add a symbol to a venue and open it",
        keys: &[],
        mapping: Mapping::Capabilities(&["catalog.add", "market.open"]),
    },
];

#[cfg(test)]
#[path = "market_palette_tests.rs"]
mod market_palette_tests;
