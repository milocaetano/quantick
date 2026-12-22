//! The palette's switch mode, which the toolbar's market button opens. Enter
//! puts the tab on another market as the trader's hand running
//! `tab.market.set`, which journals the switch, or rolls it through the act
//! `feed.contract.roll` runs, which journals nothing here.
use crate::contract_roll::{self, MarketError};
use crate::feed_source::{
    TAB_MARKET_SET_COMMAND, TabMarketSetInput, TabMarketSetResult, check_source,
};
use crate::lend::Lend;
use crate::market_palette::{MarketPalette, RunByHand, by_hand, listed_markets};
use crate::market_tab::{MarketTabHost, market};
use crate::workspace_book::switch::ask_unjournaled;
use crate::workspace_book::{WorkspaceOwner, Workspaces, set_tab_workspace, unavailable};
use quantick_control::wire::WireU64;
use quantick_control_wire::market_palette::{
    CATALOG_ADD_COMMAND, CATALOG_REMOVE_COMMAND, CatalogAddInput, CatalogAddResult,
    CatalogRemoveInput, CatalogRemoveResult,
};
use quantick_engine::bar_registry::{BUILTIN_BARS, BarConfiguration};
use quantick_engine::bar_selection::BarInputAvailability;
use quantick_stores::market_list::{
    RollOffer, SwitchChoice, SwitchTarget, roll_toast, switch_toast,
};

/// The active tab as the switch palette opens on it, with the roll its feed
/// config names.
///
/// # Errors
/// The active tab is a recording, which has no market to switch.
pub fn target<H: MarketTabHost + Lend<MarketPalette> + ?Sized>(
    app: &mut H,
) -> Result<SwitchTarget, MarketError> {
    let roll = contract_roll::offer(app).map(|(target, refusal)| RollOffer {
        target,
        refusal: refusal.map(str::to_owned),
    });
    let tab = app.tab_id_at(app.active_tab_index());
    SwitchTarget::of(&listed_markets(app), tab, roll).ok_or(MarketError::RecordedSession)
}

/// What a flow pane can cut bars from the moment its tab lands on another
/// market: the prints every provider declares at spawn, and no deal count,
/// as the timeline starts afresh. The bar is asked against this before the
/// switch, so the refusal the pane would give after it comes first instead.
const ON_ARRIVAL: BarInputAvailability = BarInputAvailability::PRINTS;

/// Put the tab on `choice`'s market, then on the bar and workspace the
/// trader picked, if any. Everything that could refuse (the tab, the pair,
/// the bar against [`ON_ARRIVAL`], the workspace) is asked before the tab or
/// the catalog changes, save the tab's source owner, whose refusal takes an
/// addition back ([`take_back`]). Answers the toast.
///
/// # Errors
/// The refusal the palette shows under its field, naming the source owner's
/// reason when it refused the switch.
pub fn switch<H: MarketTabHost + Lend<MarketPalette> + Lend<Workspaces> + ?Sized>(
    app: &mut H,
    choice: &SwitchChoice,
    run: RunByHand<'_, H>,
) -> Result<String, MarketError> {
    let bar = choice.bar.as_deref().map(arrival_bar).transpose()?;
    if let Some(name) = &choice.workspace {
        (listed_markets(app).check_workspace(name))
            .map_err(|error| MarketError::owner(error.to_string()))?;
        let mut book =
            (Lend::<Workspaces>::lend(app)).ok_or_else(|| MarketError::control(unavailable()))?;
        keeps_edits(&mut *book, choice.tab_id, name)?;
    }
    let tab = WireU64::new(choice.tab_id);
    let listed = (!choice.add).then_some(choice.symbol.as_str());
    check_source(&*app, tab, &choice.feed_id, listed).map_err(MarketError::control)?;
    // Whether the sidecar stood before the add: a take-back leaves the same.
    let added = if choice.add {
        let mut palette = Lend::<MarketPalette>::lend(app).ok_or(MarketError::Unavailable)?;
        let sidecar_existed = palette.market_catalog().sidecar_exists();
        drop(palette);
        let add = CatalogAddInput {
            feed: choice.feed_id.clone(),
            symbol: choice.symbol.clone(),
        };
        let _: CatalogAddResult = by_hand(app, &mut *run, CATALOG_ADD_COMMAND, &add)?;
        Some(sidecar_existed)
    } else {
        None
    };
    let asked = TabMarketSetInput {
        tab,
        feed: choice.feed_id.clone(),
        symbol: choice.symbol.clone(),
    };
    let landed = by_hand(app, &mut *run, TAB_MARKET_SET_COMMAND, &asked).and_then(
        |switched: TabMarketSetResult| match switched.refusal {
            Some(refusal) => Err(MarketError::SwitchRefused {
                to: choice.symbol.clone(),
                refusal,
            }),
            None => Ok(()),
        },
    );
    if let Err(refusal) = landed {
        return Err(match added {
            Some(sidecar_existed) => take_back(app, choice, sidecar_existed, refusal, run),
            None => refusal,
        });
    }
    // The door lent the book before anything moved: none of this can refuse
    // for want of it, which would leave the tab half switched.
    if let Some(name) = &choice.workspace
        && let Some(mut book) = Lend::<Workspaces>::lend(app)
    {
        set_tab_workspace(&mut *book, choice.tab_id, name).map_err(MarketError::control)?;
    }
    if let Some(bar) = bar {
        (Lend::<MarketPalette>::lend(app))
            .ok_or(MarketError::Unavailable)?
            .market_tabs()
            .set_flow_bar(choice.tab_id, bar)?;
    }
    Ok(switch_toast(&choice.symbol))
}

/// An add-and-switch whose switch did not land takes its addition back
/// through the palette's own removal, so the catalog and its sidecar end as
/// they were: absent again when the add created it. Answers `toast`, and
/// says so when the take-back is refused: the market then stays listed,
/// never silently.
fn take_back<H: Lend<MarketPalette> + ?Sized>(
    app: &mut H,
    choice: &SwitchChoice,
    sidecar_existed: bool,
    cause: MarketError,
    run: RunByHand<'_, H>,
) -> MarketError {
    let remove = CatalogRemoveInput {
        feed: choice.feed_id.clone(),
        symbol: choice.symbol.clone(),
    };
    match by_hand::<_, _, CatalogRemoveResult>(app, run, CATALOG_REMOVE_COMMAND, &remove) {
        Ok(_) => {
            if !sidecar_existed && let Some(mut palette) = Lend::<MarketPalette>::lend(app) {
                palette.market_catalog().restore_absent_sidecar();
            }
            cause
        }
        Err(refusal) => MarketError::StaysListed {
            cause: Box::new(cause),
            symbol: choice.symbol.clone(),
            refusal: refusal.to_string(),
        },
    }
}

/// `text` as a bar the pane takes on arrival.
fn arrival_bar(text: &str) -> Result<BarConfiguration, MarketError> {
    let bad_bar = |reason: String| MarketError::BadBar {
        bar: text.to_owned(),
        reason,
    };
    let bar = BUILTIN_BARS
        .parse(text)
        .map_err(|error| bad_bar(error.to_string()))?;
    match ON_ARRIVAL.refusal(bar.requirements()) {
        Some(unavailable) => Err(bad_bar(unavailable.reason().to_string())),
        None => Ok(bar),
    }
}

/// Roll tab `tab_id` from `from_symbol` to the contract its feed names next,
/// asking the roll's own rule and running its own act. Not the call: off a
/// contract the feed reports unlisted, `feed.contract.roll` leaves the note
/// "no longer listed; rolled to" in the status bar, and a retry on the
/// target answers instead of refusing. The palette does neither.
///
/// # Errors
/// The roll's refusal, or the tab moved on since the palette opened.
pub fn roll<H: MarketTabHost + ?Sized>(
    app: &mut H,
    tab_id: u64,
    from_symbol: &str,
) -> Result<String, MarketError> {
    let index =
        crate::tabs::tab_index(app, Some(WireU64::new(tab_id))).map_err(MarketError::control)?;
    let current = market(&*app, index).ok_or(MarketError::TabGone)?;
    if current.symbol != from_symbol {
        return Err(MarketError::TabMoved {
            from_symbol: from_symbol.to_owned(),
        });
    }
    let next = (contract_roll::target(&*app, index))
        .ok_or(MarketError::TabGone)?
        .map_err(MarketError::Roll)?;
    contract_roll::apply(app, index, &next)?;
    Ok(roll_toast(&next))
}

/// A workspace picked here never drops edits unasked: the row's question is
/// asked (a pending autosave write goes through first); the palette putting
/// no question, a switch that would still drop them is refused before
/// anything moves, as `tab.workspace.set` refuses one without `edits`.
fn keeps_edits(host: &mut dyn WorkspaceOwner, tab: u64, name: &str) -> Result<(), MarketError> {
    if !(host.workspace_book()).is_some_and(|book| book.tab_state(tab).is_some()) {
        return Ok(());
    }
    let asked = ask_unjournaled(host, tab, name).map_err(MarketError::control)?;
    asked.map_or(Ok(()), |asked| {
        let text = quantick_control_wire::window_menu::switch_keeps_edits;
        Err(MarketError::KeepsEdits(text(
            &asked.workspace,
            &asked.target,
        )))
    })
}
