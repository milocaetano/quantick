//! Open a market, show its palette, list what it lists, and add a market to
//! its venue or take an added one back out. The palette's Enter and Delete
//! and the calls go through [`open`], [`add`], [`remove`] and [`settle`]
//! here, over the headless market list, so the two doors cannot decide
//! differently. The host lends primitives only.
use crate::call::{answer, parse, write_failed};
use crate::lend::WorkspaceLender;
use crate::notify::NotifyAccess;
use crate::wire::market_palette::PALETTE_OPENED_EVENT_KIND;
use crate::wire::market_palette::{
    CATALOG_ADD, CATALOG_REMOVE, CATALOG_WRITE_FAILED_CODE, CATALOG_WRITES_REFUSED_CODE, CatalogAddInput, CatalogAddResult,
    CatalogRemoveInput, CatalogRemoveResult, MARKET_LIST, MARKET_OPEN, MARKET_PALETTE_OPEN,
    MAX_LISTED_MARKETS, MarketKind, MarketListGroup, MarketListInput, MarketListResult,
    MarketListRow, MarketListStatus, MarketOpenInput, MarketOpenResult, MarketPaletteOpenInput,
    MarketPaletteOpenResult,
};
use quantick_control::error::{ControlError, codes};
use quantick_control::wire::WireU64;
use quantick_control::{registry::RegistryError, wire::ActorContext};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::authority::{MARKET_MODULE_ID, spec_descriptor};
use quantick_control_host::journal::NewEvent;
use quantick_engine::bar_registry::{BUILTIN_BARS, BarConfiguration};
use quantick_stores::market_list::{
    COMMAND_PREFIX, MarketListing, MarketRow, MarketSnapshot, MarketStatus, OpenChoice,
    PaletteIntent, SwitchTarget, VenueKind, focus_target, focus_toast, list_markets, open_toast,
    tab_refusal,
};
use quantick_stores::symbol_catalog::{CatalogRefusal, SymbolCatalog};
use serde_json::Value;

pub(super) const UNAVAILABLE: &str = "markets cannot be opened here";

/// The new tab's id, or why it did not open.
pub type TabOpening = Result<u64, String>;

/// The palette on screen, or why it is not.
pub type PaletteShowing = Result<(), ControlError>;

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
}

/// The door to the window's [`MarketPaletteOwner`]; a window without one
/// lends nothing, which every call answers as unavailable.
pub trait MarketPaletteHost {
    fn market_palette(&mut self) -> Option<Box<dyn MarketPaletteOwner + '_>>;
    /// The markets listed now; none where the window lends no palette.
    fn listed_markets(&mut self) -> MarketSnapshot {
        (self.market_palette()).map_or_else(MarketSnapshot::default, |owner| owner.listed_markets())
    }
}

/// Every window that lends its calls lends the palette owner.
impl<H: WorkspaceLender + ?Sized> MarketPaletteHost for H
where
    for<'a> H::Calls<'a>: Into<Box<dyn MarketPaletteOwner + 'a>>,
{
    fn market_palette(&mut self) -> Option<Box<dyn MarketPaletteOwner + '_>> {
        Some(self.calls().into())
    }
}

/// Lent calls that are themselves the owner convert as they are.
impl<'a, T: MarketPaletteOwner + 'a> From<T> for Box<dyn MarketPaletteOwner + 'a> {
    fn from(owner: T) -> Self {
        Box::new(owner)
    }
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
    fn set_flow_bar(&mut self, tab: u64, bar: BarConfiguration) -> Result<(), String>;
}

/// Show the palette on `query`; with `switch`, in switch mode on the active
/// tab, which a recording refuses.
///
/// # Errors
/// The refusal, or a host without a palette.
pub fn show<H: crate::market_switch::SwitchHost + ?Sized>(
    app: &mut H,
    query: &str,
    switch: bool,
) -> Result<(), ControlError> {
    let target = switch.then(|| crate::market_switch::target(app));
    let target = target.transpose().map_err(ControlError::invalid_request)?;
    let mut palette =
        (app.market_palette()).ok_or_else(|| ControlError::invalid_request(UNAVAILABLE))?;
    palette.show_market_palette(query, target);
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
pub fn open<H: MarketPaletteHost + ?Sized>(
    app: &mut H,
    asked: &OpenChoice,
) -> Result<Opened, String> {
    let named = named_bar(asked)?;
    let snapshot = app.listed_markets();
    let choice = snapshot.choice(
        (asked.feed_id.as_str(), asked.symbol.as_str()),
        named.map(|spec| spec.to_config_string()),
        Some(asked.workspace.clone()),
        asked.background,
    )?;
    let (feed, symbol) = (choice.feed_id.as_str(), choice.symbol.as_str());
    if let Some(tab) = focus_target(&snapshot.open, feed, symbol, &choice.bar, &choice.workspace) {
        if let Some(mut palette) = app.market_palette() {
            palette.market_tabs().focus_tab(tab.position - 1);
        }
        let (tab, focused) = (tab.tab_id, Some(tab.position));
        return Ok(Opened {
            choice,
            tab,
            focused,
        });
    }
    let bar = named_bar(&choice)?;
    let tab = (app.market_palette())
        .ok_or(UNAVAILABLE)?
        .market_tabs()
        .open_tab(&choice, bar)?;
    Ok(Opened {
        choice,
        tab,
        focused: None,
    })
}

/// The bar `asked` names, parsed; `None` when it leaves the bar to the new
/// tab ([`OpenChoice::inherit_bar`]).
fn named_bar(asked: &OpenChoice) -> Result<Option<BarConfiguration>, String> {
    if asked.inherit_bar {
        return Ok(None);
    }
    let spec = BUILTIN_BARS.parse(&asked.bar);
    spec.map(Some)
        .map_err(|error| format!("Bars {}: {error}", asked.bar))
}

/// Bring tab `tab_id` forward, wherever it sits on the strip now.
fn focus<H: MarketPaletteHost + ?Sized>(
    app: &mut H,
    tab_id: u64,
    symbol: &str,
) -> Result<String, String> {
    let snapshot = app.listed_markets();
    let tab = (snapshot.open.iter())
        .find(|tab| tab.tab_id == tab_id)
        .ok_or_else(|| format!("The tab showing {symbol} has closed"))?;
    if let Some(mut palette) = app.market_palette() {
        palette.market_tabs().focus_tab(tab.position - 1);
    }
    Ok(focus_toast(symbol, tab.position))
}

/// Take a symbol the trader added out of its feed's list, unless the catalog
/// refuses (its rule, asked first) or a tab is showing it.
///
/// # Errors
/// The refusal, or the sidecar write the catalog could not make.
pub fn remove<H: MarketPaletteHost + ?Sized>(
    app: &mut H,
    feed: &str,
    symbol: &str,
) -> Result<(), CatalogRefusal> {
    let mut palette = app.market_palette().ok_or_else(unavailable)?;
    let check = palette.market_catalog().check_remove(feed, symbol);
    check.map_err(CatalogRefusal::Rule)?;
    if let Some(reason) = tab_refusal(&palette.listed_markets().open, feed, symbol) {
        return Err(CatalogRefusal::Rule(reason));
    }
    palette.market_catalog().remove(feed, symbol)
}

/// Put `symbol` in feed `feed`'s list and the added-symbols file, unless the
/// catalog refuses it; nothing is written then.
///
/// # Errors
/// The catalog's refusal, its failed sidecar write, or a host without a
/// palette.
pub fn add<H: MarketPaletteHost + ?Sized>(
    app: &mut H,
    feed: &str,
    symbol: &str,
) -> Result<(), CatalogRefusal> {
    let mut palette = app.market_palette().ok_or_else(unavailable)?;
    palette.market_catalog().add(feed, symbol)
}

fn unavailable() -> CatalogRefusal {
    CatalogRefusal::Rule(UNAVAILABLE.to_owned())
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

/// Do what the palette asked: `Some(toast)` when it opened something and
/// closes, `None` when it stays open.
///
/// # Errors
/// The refusal the palette shows under its field.
pub fn settle<H: crate::market_switch::SwitchHost + ?Sized>(
    app: &mut H,
    intent: PaletteIntent,
) -> Result<Option<String>, String> {
    let choice = match intent {
        PaletteIntent::Open(choice) => choice,
        // Everything the open could refuse, before the catalog changes: a
        // refused add adds nothing.
        PaletteIntent::Add(choice) => {
            named_bar(&choice)?;
            app.listed_markets().check_workspace(&choice.workspace)?;
            add(app, &choice.feed_id, &choice.symbol)?;
            choice
        }
        PaletteIntent::Focus { tab_id, symbol } => return focus(app, tab_id, &symbol).map(Some),
        PaletteIntent::Remove { feed_id, symbol } => {
            return (remove(app, &feed_id, &symbol).map(|()| None)).map_err(String::from);
        }
        PaletteIntent::Switch(choice) => {
            return crate::market_switch::switch(app, &choice).map(Some);
        }
        PaletteIntent::Roll {
            tab_id,
            from_symbol,
        } => return crate::market_switch::roll(app, tab_id, &from_symbol).map(Some),
    };
    let opened = open(app, &choice)?;
    Ok(Some(open_toast(&opened.choice, opened.focused)))
}

/// The size a bar kind opens on when the trader picks it: its registry
/// default, as the config writes it; empty for a kind the registry lacks.
#[must_use]
pub fn default_bar_size(kind: &str) -> String {
    (BUILTIN_BARS.find(kind)).map_or_else(
        |_| String::new(),
        |bar| bar.parameter.format(bar.parameter.default),
    )
}

/// Outside the replay trace: a recorded call must not open tabs or edit the
/// venue lists when a session re-runs.
pub fn register<H: crate::market_switch::SwitchHost + ?Sized, A: NotifyAccess>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    registry.register_outside_replay(
        spec_descriptor::<MarketOpenInput, MarketOpenResult>(&MARKET_OPEN),
        open_call,
    )?;
    registry.register_outside_replay(
        spec_descriptor::<MarketPaletteOpenInput, MarketPaletteOpenResult>(&MARKET_PALETTE_OPEN),
        palette_call,
    )?;
    registry.register_outside_replay(
        spec_descriptor::<CatalogRemoveInput, CatalogRemoveResult>(&CATALOG_REMOVE),
        remove_call,
    )?;
    registry.register_outside_replay(
        spec_descriptor::<CatalogAddInput, CatalogAddResult>(&CATALOG_ADD),
        add_call,
    )?;
    registry.register_outside_replay(
        spec_descriptor::<MarketListInput, MarketListResult>(&MARKET_LIST),
        list_call,
    )
}

fn open_call<H: MarketPaletteHost + ?Sized, A>(
    app: &mut H,
    _: &mut A,
    _: &ActorContext,
    value: &Value,
) -> Result<Value, ControlError> {
    let request: MarketOpenInput = parse(value)?;
    let market = (request.feed.as_str(), request.symbol.as_str());
    let (bar, workspace) = (request.bar.clone(), request.workspace.clone());
    let asked = (app.listed_markets())
        .choice(market, bar, workspace, request.background)
        .map_err(ControlError::invalid_request)?;
    let Opened {
        choice,
        tab,
        focused,
    } = open(app, &asked).map_err(ControlError::invalid_request)?;
    answer(&MarketOpenResult {
        tab_id: WireU64::new(tab),
        focused: focused.is_some(),
        feed: choice.feed_id,
        symbol: choice.symbol,
        bar: choice.bar,
        workspace: choice.workspace,
        background: choice.background,
    })
}

fn palette_call<H: crate::market_switch::SwitchHost + ?Sized, A: NotifyAccess>(
    app: &mut H,
    access: &mut A,
    actor: &ActorContext,
    value: &Value,
) -> Result<Value, ControlError> {
    let MarketPaletteOpenInput { query, switch } = parse(value)?;
    show(app, &query, switch)?;
    let payload = serde_json::json!({ "query": query, "switch": switch });
    access.record_event(NewEvent::by(
        MARKET_MODULE_ID,
        PALETTE_OPENED_EVENT_KIND,
        actor,
        payload,
    ));
    answer(&MarketPaletteOpenResult { query, switch })
}

fn remove_call<H: MarketPaletteHost + ?Sized, A>(
    app: &mut H,
    _: &mut A,
    _: &ActorContext,
    value: &Value,
) -> Result<Value, ControlError> {
    let CatalogRemoveInput { feed, symbol } = parse(value)?;
    remove(app, &feed, &symbol).map_err(catalog_refusal)?;
    answer(&CatalogRemoveResult { feed, symbol })
}

fn add_call<H: MarketPaletteHost + ?Sized, A>(
    app: &mut H,
    _: &mut A,
    _: &ActorContext,
    value: &Value,
) -> Result<Value, ControlError> {
    let CatalogAddInput { feed, symbol } = parse(value)?;
    add(app, &feed, &symbol).map_err(catalog_refusal)?;
    answer(&CatalogAddResult { feed, symbol })
}

fn list_call<H: MarketPaletteHost + ?Sized, A>(
    app: &mut H,
    _: &mut A,
    _: &ActorContext,
    value: &Value,
) -> Result<Value, ControlError> {
    let MarketListInput { query } = parse(value)?;
    if query.trim_start().starts_with(COMMAND_PREFIX) {
        return Err(ControlError::invalid_request(
            "a query starting with > lists the palette's commands, not markets",
        ));
    }
    let palette = app.market_palette();
    let snapshot = palette.ok_or_else(|| ControlError::invalid_request(UNAVAILABLE))?;
    let listing = list_markets(&snapshot.listed_markets().world(), &query);
    answer(&listed(&listing))
}

/// `listing` on the wire, its first [`MAX_LISTED_MARKETS`] rows in order.
fn listed(listing: &MarketListing) -> MarketListResult {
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
        .filter(|group| !group.rows.is_empty())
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
            MarketStatus::Add => MarketListStatus::Add,
            MarketStatus::ThisTab => MarketListStatus::ThisTab,
            MarketStatus::Roll { from, refused } => MarketListStatus::Roll {
                from: from.clone(),
                refused: *refused,
            },
        },
        bar: row.bar.clone(),
        context_bars: row.context_bars.clone(),
    }
}

#[cfg(test)]
#[path = "market_palette_tests.rs"]
mod market_palette_tests;
