#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![allow(clippy::unreachable)]
use super::*;
use crate::contract_roll::AutoRoll;
use crate::feed_source::SourceSwitchRefusal;
use crate::home_tab::{Home, HomeTab};
use crate::market_tab::FeedSelection;
use crate::market_tab::RecoveredFeed;
use crate::market_tab::{LentTab, MarketTab, MarketTabHost, SourceOutcome};
use crate::market_windows::{TabOperation, WindowsSnapshot};
use crate::test_support::call_as_assistant;
use crate::test_support::{FakeAccess, FakeWindow};
use crate::workspace_book::PersistError;
use quantick_control::envelope::ActorContext;
use quantick_control::error::codes;
use quantick_control_wire::market_palette::LIST_COMMAND;
use quantick_control_wire::market_palette::default_bar_size;
use quantick_control_wire::workspace::MarketWindowSnapshot;
use quantick_session::{HistoryAct, HistoryOutcome, SessionSnapshot};
use quantick_sources::recovery::Recovery;
use quantick_stores::config::AppConfig;
use quantick_stores::market_list::{
    OpenMarket, SwitchChoice, Venue, VenueKind, roll_toast, switch_toast,
};
use quantick_stores::workspaces::WorkspaceBook;
use quantick_workspace::arrangement::strip::{MarketShown, StripSurface};
use quantick_workspace::write_refusal::refuse_test_writes;
use serde_json::Value;

const UNAVAILABLE_MESSAGE: &str = "markets cannot be opened here";

/// Binance with BTCUSDT from the config and PEPEUSDT the trader added; tab 5
/// shows BTCUSDT at tick 50 on Default.
struct Host {
    snapshot: MarketSnapshot,
    book: WorkspaceBook,
    focused: Vec<usize>,
    opened: Vec<(String, String, String, bool)>,
    /// The workspace each opened tab is to join, by tab id.
    arrivals: Vec<(u64, Option<String>)>,
    added: quantick_stores::symbols_file::AddedSymbols,
    catalog_path: std::path::PathBuf,
    _scratch: crate::scratch::ScratchDir,
    lends_palette: bool,
    palette: Option<(String, bool)>,
    /// Tab 5: what it shows, and every switch and paper state asked of it.
    tab: PaletteTab,
    /// The feed offers what the palette lists; the config rolls BTCUSDT on
    /// to PEPEUSDT.
    config: quantick_stores::config::AppConfig,
    flow_bars: Vec<(u64, String)>,
    default: quantick_sources::history_reach::HistoryReach,
    /// Whether the window lends its workspaces; a host without them refuses.
    lends_workspaces: bool,
    /// The select call refuses.
    refuses_select: bool,
    /// The tab window 3 shows; 8 is one the palette does not list.
    selected: u64,
    /// The palette's own window, then window 3, which holds every open tab.
    homes: [StripSurface; 2],
}

impl Host {
    fn new() -> Self {
        let snapshot = MarketSnapshot {
            venues: vec![Venue {
                feed_id: "binance".to_owned(),
                name: "Binance".to_owned(),
                chip: 'B',
                kind: VenueKind::Live,
                bar: Some("tick:50".to_owned()),
                bridged: false,
            }],
            open: vec![OpenMarket {
                tab_id: 5,
                position: 1,
                feed_id: "binance".to_owned(),
                symbol: "BTCUSDT".to_owned(),
                asset: "BTCUSDT".to_owned(),
                workspace: "Default".to_owned(),
                bar: "tick:50".to_owned(),
                context_bars: Vec::new(),
                replay: false,
                streaming: true,
                price: None,
                trades_per_s: None,
            }],
            workspaces: vec!["Default".to_owned(), "Swing".to_owned()],
            ..MarketSnapshot::default()
        };
        let mut book = WorkspaceBook::default();
        book.open_tab(1);
        book.save_as(1, "Swing").unwrap();
        // Tab 9 is the one an open makes: the book does not hold it yet, as
        // the window's book adopts a tab only once its panes stand.
        let scratch = crate::scratch::ScratchDir::new("market-palette");
        let mut added = quantick_stores::symbols_file::AddedSymbols::default();
        added.add("binance", "PEPEUSDT");
        let mut config = crate::test_support::fake_config(&[(
            "binance",
            &["BTCUSDT"],
            &[("BTCUSDT", "PEPEUSDT")],
        )]);
        config.merge_added_symbols(&added);
        config.default_feed = "binance".to_owned();
        config.default_symbol = "BTCUSDT".to_owned();
        Self {
            snapshot,
            book,
            focused: Vec::new(),
            opened: Vec::new(),
            arrivals: Vec::new(),
            added,
            catalog_path: scratch.join("symbols.toml"),
            _scratch: scratch,
            lends_palette: true,
            palette: None,
            tab: PaletteTab {
                market: ("binance".to_owned(), "BTCUSDT".to_owned()),
                switches: Vec::new(),
                paper_open: false,
                answer: SourceOutcome::Applied,
                unlisted: None,
                roll: AutoRoll::default(),
            },
            config,
            flow_bars: Vec::new(),
            default: crate::test_support::FAKE_DEFAULT_REACH,
            lends_workspaces: true,
            refuses_select: false,
            selected: 8,
            homes: Default::default(),
        }
    }
}

/// The host's book, lent as the [`crate::workspace_book::Workspaces`] family on its
/// one market tab.
struct LentBook<'a>(&'a mut WorkspaceBook);

impl crate::workspace_book::WorkspaceOwner for LentBook<'_> {
    fn workspace_book(&mut self) -> Option<&mut WorkspaceBook> {
        Some(self.0)
    }
    fn persist_workspace_book(&mut self) -> Result<(), PersistError> {
        Ok(())
    }
}

crate::test_support::fake_tab_directory!(LentBook<'_>, |_host| [5]);

impl Lend<MarketPalette> for Host {
    fn lend(&mut self) -> Option<Box<dyn MarketPaletteOwner + '_>> {
        self.lends_palette
            .then(|| Box::new(self) as Box<dyn MarketPaletteOwner>)
    }
}

impl MarketPaletteOwner for &mut Host {
    fn listed_markets(&self) -> MarketSnapshot {
        let mut snapshot = self.snapshot.clone();
        snapshot.markets = self.config.market_catalog(&self.added).1;
        snapshot
    }
    fn market_tabs(&mut self) -> Box<dyn MarketTabs + '_> {
        Box::new(&mut **self)
    }
    fn market_catalog(&mut self) -> SymbolCatalog<'_> {
        SymbolCatalog {
            config: &mut self.config,
            added: &mut self.added,
            path: &self.catalog_path,
        }
    }
    fn show_market_palette(&mut self, query: &str, target: Option<SwitchTarget>) {
        self.palette = Some((query.to_owned(), target.is_some()));
    }
}

impl MarketTabs for &mut Host {
    fn focus_tab(&mut self, index: usize) {
        self.focused.push(index);
    }
    fn open_tab(&mut self, choice: &OpenChoice, bar: Option<BarConfiguration>) -> TabOpening {
        let (feed, symbol) = (choice.feed_id.clone(), choice.symbol.clone());
        let bar = bar.map_or_else(|| INHERITED.to_owned(), |bar| bar.to_config_string());
        self.opened.push((feed, symbol, bar, choice.background));
        self.arrivals.push((9, choice.arrival()));
        Ok(9)
    }
    fn set_flow_bar(&mut self, tab: u64, bar: BarConfiguration) -> Result<(), OwnerFault> {
        self.flow_bars.push((tab, bar.to_config_string()));
        Ok(())
    }
}

// Tab 5 is the only market tab.
crate::test_support::fake_tab_directory!(Host, |_host| [5]);

impl crate::lend::Lend<crate::workspace_book::Workspaces> for Host {
    fn lend(&mut self) -> Option<Box<dyn crate::workspace_book::WorkspaceOwner + '_>> {
        let lent: Box<dyn crate::workspace_book::WorkspaceOwner + '_> =
            Box::new(LentBook(&mut self.book));
        self.lends_workspaces.then_some(lent)
    }
}

/// The market tab 5 shows, every switch and paper state asked of it, and
/// what its source owner answers a switch with; it moves only on `Applied`.
struct PaletteTab {
    market: (String, String),
    switches: Vec<(String, String)>,
    paper_open: bool,
    answer: SourceOutcome,
    /// The contract the feed reports unlisted.
    unlisted: Option<String>,
    roll: AutoRoll,
}

impl MarketTab for PaletteTab {
    fn market(&self) -> FeedSelection {
        FeedSelection {
            feed_id: self.market.0.clone(),
            symbol: self.market.1.clone(),
            replay: false,
        }
    }
    fn switch_market(&mut self, _config: &AppConfig, feed_id: &str, symbol: &str) -> SourceOutcome {
        self.switches.push((feed_id.to_owned(), symbol.to_owned()));
        if self.answer.applied() {
            self.market = (feed_id.to_owned(), symbol.to_owned());
        }
        self.answer
    }
    fn paper_open(&self) -> bool {
        self.paper_open
    }
    fn unlisted(&self) -> Option<String> {
        self.unlisted.clone()
    }
    fn roll_memory(&mut self) -> &mut AutoRoll {
        &mut self.roll
    }
    fn recover(&mut self, _config: &AppConfig, _recovery: Recovery) -> RecoveredFeed {
        unreachable!("the palette never recovers the feed")
    }
    fn pages_history(&self, _config: &AppConfig) -> bool {
        false
    }
    fn history(&mut self, _config: &AppConfig, _act: HistoryAct) -> HistoryOutcome {
        unreachable!("the palette never presses History")
    }
    fn load_older_candles(
        &mut self,
        _: &AppConfig,
        _: u64,
    ) -> (bool, quantick_sources::candles::OlderCandles) {
        unreachable!("the palette never asks for candles")
    }
    fn session(&self) -> SessionSnapshot {
        unreachable!("the palette never presses History")
    }
}

impl crate::OpenTabs for Host {
    type Tab = PaletteTab;
    type Workspace = Self;
    fn workspace_reads(&self) -> &Self {
        self
    }
    fn tab_count(&self) -> usize {
        1
    }
    fn open_tab(&self, _index: usize) -> Option<&PaletteTab> {
        Some(&self.tab)
    }
    fn config(&self) -> &AppConfig {
        &self.config
    }
    fn rail_magnet(&self) -> bool {
        false
    }
}
impl MarketTabHost for Host {
    fn market_tab_mut(&mut self, _index: usize) -> Option<LentTab<'_>> {
        Some(LentTab {
            tab: &mut self.tab,
            config: &self.config,
            history_default: &mut self.default,
        })
    }
    fn drawing_gesture_on(&self, _feed_id: &str, _from: &str, _to: &str) -> bool {
        false
    }
    fn carry_market_drawings(&mut self, _feed_id: &str, _from: &str, _to: &str) -> usize {
        0
    }
}

impl Lend<Home> for Host {
    fn lend(&mut self) -> Option<HomeTab<'_>> {
        Some(HomeTab::new(&mut self.homes[0], shown(5)))
    }
}

fn shown(tab_id: u64) -> MarketShown<'static> {
    MarketShown {
        tab_id,
        label: "BTCUSDT",
        replaying: false,
    }
}

/// Window 3 holds every open tab; a select on it is a focus, off its Home.
impl NativeWindowHost for Host {
    fn market_windows(&self) -> WindowsSnapshot {
        let open = self.snapshot.open.iter();
        WindowsSnapshot {
            windows: vec![MarketWindowSnapshot {
                window_id: WireU64::new(3),
                ordered_tab_ids: open.map(|tab| WireU64::new(tab.tab_id)).collect(),
                selected_tab_id: WireU64::new(self.selected),
                omitted_tabs: WireU64::new(0),
                observed: None,
            }],
            ..WindowsSnapshot::default()
        }
    }
    fn operate_market_tabs(
        &mut self,
        operation: TabOperation,
    ) -> Result<TabOperationResult, ControlError> {
        let TabOperation::Select(asked) = operation else {
            unreachable!("the palette only selects")
        };
        if self.refuses_select {
            return Err(ControlError::invalid_request("market_window.missing_tab"));
        }
        assert_eq!(asked.window_id.get(), 3, "the window that holds the tab");
        let mut open = self.snapshot.open.iter();
        (self.focused).extend(open.position(|tab| tab.tab_id == asked.tab_id.get()));
        self.selected = asked.tab_id.get();
        self.homes[1].show_market();
        Ok(TabOperationResult {
            changed: true,
            tab_id: Some(asked.tab_id),
            source_window_id: None,
            window_id: Some(asked.window_id),
            position: None,
            drag: Default::default(),
        })
    }
}

/// What [`MarketTabs::open_tab`] records for an open that names no bar.
const INHERITED: &str = "inherited";

/// Call `C` on `host` as an agent, decoded and encoded as the dock does.
fn call<C: Call<Host>>(host: &mut Host, value: Value) -> Result<Value, ControlError> {
    call_as_assistant::<C, _>(host, &value)
}

/// The window's registry over the calls the palette runs.
fn registry() -> ActionRegistry<Host, FakeAccess> {
    let mut actions = ActionRegistry::new();
    register(&mut actions).unwrap();
    crate::feed_source::register(&mut actions).unwrap();
    crate::market_windows::register(&mut actions).unwrap();
    crate::home_tab::register(&mut actions).unwrap();
    actions
}

/// [`super::settle`] as the window runs it, its calls through the registry as
/// the trader; keeps each call's id and what they journaled.
fn settle_noting(
    host: &mut Host,
    intent: PaletteIntent,
) -> (
    Result<Option<String>, MarketError>,
    Vec<&'static str>,
    FakeAccess,
) {
    let (actions, mut access, mut ran) = (registry(), FakeAccess::with_budget(0), Vec::new());
    let settled = super::settle(host, intent, &mut |host: &mut Host, call| {
        ran.push(call.id);
        let action = actions.lookup(call.id, call.version).unwrap();
        (action.handler)(host, &mut access, &FakeWindow::trader(), &call.input)
    });
    (settled, ran, access)
}

fn settle(host: &mut Host, intent: PaletteIntent) -> Result<Option<String>, MarketError> {
    settle_noting(host, intent).0
}

/// `market.palette.open` on `host` as `actor` asks it.
fn palette_call(
    host: &mut Host,
    access: &mut FakeAccess,
    actor: &ActorContext,
    value: &Value,
) -> Result<Value, ControlError> {
    crate::call::handler::<MarketPaletteOpenInput, Host, FakeAccess>()(host, access, actor, value)
}

#[test]
fn the_same_market_bar_and_workspace_focuses_the_tab_and_opens_nothing() {
    let mut host = Host::new();
    let answer = call::<MarketOpenInput>(
        &mut host,
        serde_json::json!({"feed": "binance", "symbol": "BTCUSDT"}),
    )
    .unwrap();
    assert_eq!(
        (answer["tab_id"].as_str(), answer["focused"].as_bool()),
        (Some("5"), Some(true))
    );
    assert_eq!(host.focused, [0]);
    assert!(host.opened.is_empty());
}

#[test]
fn another_bar_or_workspace_opens_a_second_tab_and_puts_it_on_the_workspace() {
    let mut host = Host::new();
    let answer = call::<MarketOpenInput>(
        &mut host,
        serde_json::json!({"feed": "binance", "symbol": "BTCUSDT", "bar": "tick:0200",
            "workspace": "Swing", "background": true}),
    )
    .unwrap();
    assert_eq!(answer["focused"], false);
    assert_eq!(
        answer["bar"], "tick:200",
        "the bar answers as the config writes it"
    );
    assert_eq!(
        host.opened,
        [(
            "binance".to_owned(),
            "BTCUSDT".to_owned(),
            "tick:200".to_owned(),
            true
        )]
    );
    assert_eq!(answer["workspace"], "Swing");
    assert_eq!(
        host.arrivals,
        [(9, Some("Swing".to_owned()))],
        "the new tab joins Swing when the book adopts it"
    );
    assert!(
        host.book.tab_state(9).is_none(),
        "the open never sets a workspace on a tab the book does not hold yet"
    );
}

/// A workspace the open cannot take is refused before any tab exists: a
/// refused call opens nothing.
#[test]
fn a_refused_workspace_opens_no_tab() {
    let mut host = Host::new();
    let refused = call::<MarketOpenInput>(
        &mut host,
        serde_json::json!({"feed": "binance", "symbol": "PEPEUSDT", "workspace": "Gone"}),
    );
    assert!(refused.is_err());
    assert!(host.opened.is_empty() && host.arrivals.is_empty());
}

#[test]
fn a_stranger_market_a_bad_bar_and_an_unknown_workspace_open_nothing() {
    let mut host = Host::new();
    for value in [
        serde_json::json!({"feed": "binance", "symbol": "SOLUSDT"}),
        serde_json::json!({"feed": "binance", "symbol": "BTCUSDT", "bar": "tick"}),
        serde_json::json!({"feed": "binance", "symbol": "BTCUSDT", "workspace": "Nope"}),
        serde_json::json!({"feed": "binance"}),
    ] {
        assert!(
            call::<MarketOpenInput>(&mut host, value.clone()).is_err(),
            "{value}"
        );
    }
    assert!(host.opened.is_empty() && host.focused.is_empty());
}

/// The catalog decides what may leave and says why first; the palette adds
/// only that a tab must not be showing it. BTCUSDT is both shipped and on
/// tab 5, and the reason given is the one closing the tab would not lift.
#[test]
fn removal_asks_the_catalog_then_waits_for_no_tab_to_show_the_market() {
    let mut host = Host::new();
    let remove_symbol = |host: &mut Host, symbol: &str| {
        let input = serde_json::json!({"feed": "binance", "symbol": symbol});
        call::<CatalogRemoveInput>(host, input)
    };
    let refused = remove_symbol(&mut host, "BTCUSDT").unwrap_err().message;
    assert!(refused.contains("config file"), "{refused}");
    let mut shown = host.snapshot.open[0].clone();
    (shown.tab_id, shown.symbol) = (6, "PEPEUSDT".to_owned());
    host.snapshot.open.push(shown);
    let refused = remove_symbol(&mut host, "PEPEUSDT").unwrap_err().message;
    assert!(refused.contains("close it first"), "{refused}");
    assert!(host.added.contains("binance", "PEPEUSDT"), "nothing moved");
    host.snapshot.open.pop();

    let removed = remove_symbol(&mut host, "PEPEUSDT").unwrap();

    assert_eq!(removed["symbol"], "PEPEUSDT");
    assert!(!host.added.contains("binance", "PEPEUSDT"));
}

#[test]
fn the_palette_opens_with_its_query() {
    let mut host = Host::new();
    let mut access = FakeAccess::with_budget(0);
    let value = serde_json::json!({"query": "> "});
    let answer = palette_call(&mut host, &mut access, &FakeWindow::assistant(), &value).unwrap();
    assert_eq!(answer["query"], "> ");
    assert_eq!(answer["switch"], false);
    assert_eq!(host.palette, Some(("> ".to_owned(), false)));
    assert_eq!(access.events.len(), 1, "the palette coming up is journaled");
    let value = serde_json::json!({"switch": true});
    let answer = palette_call(&mut host, &mut access, &FakeWindow::assistant(), &value).unwrap();
    assert_eq!(answer["switch"], true);
    assert_eq!(host.palette, Some((String::new(), true)), "switch mode");
    assert_eq!(access.events[1].payload["switch"], true);
}

#[test]
fn switch_mode_on_a_recording_is_refused_before_the_palette_shows() {
    let mut host = Host::new();
    host.snapshot.open[0].replay = true;
    let mut access = FakeAccess::with_budget(0);
    let value = serde_json::json!({"switch": true});
    let refused = palette_call(&mut host, &mut access, &FakeWindow::assistant(), &value);
    let refused = refused.unwrap_err().message;
    assert_eq!(refused, "A recorded session has no market to switch");
    assert_eq!(host.palette, None);
    assert!(access.events.is_empty(), "nothing came up to journal");
    show(&mut host, "", false).unwrap();
    assert_eq!(
        host.palette,
        Some((String::new(), false)),
        "plain mode still opens"
    );
}

#[test]
fn the_palette_settles_an_add_by_adding_then_opening_and_a_refusal_adds_nothing() {
    let mut host = Host::new();
    let choice = |symbol: &str| OpenChoice {
        feed_id: "binance".to_owned(),
        symbol: symbol.to_owned(),
        bar: "tick:50".to_owned(),
        context_bars: Vec::new(),
        inherit_bar: false,
        workspace: "Default".to_owned(),
        background: false,
    };
    assert_eq!(
        settle(&mut host, PaletteIntent::Add(choice("BTCUSDT"))).map_err(|error| error.to_string()),
        Err("binance already offers BTCUSDT".to_owned())
    );
    assert!(host.added.for_feed("binance") == ["PEPEUSDT"] && host.opened.is_empty());
    let gate = refuse_test_writes();
    let unsaved = settle(&mut host, PaletteIntent::Add(choice("SOLUSDT")));
    drop(gate);
    let unsaved = unsaved
        .expect_err("an add the sidecar cannot keep is refused")
        .to_string();
    assert!(unsaved.contains("added-symbols file"), "{unsaved}");
    assert!(host.added.for_feed("binance") == ["PEPEUSDT"] && host.opened.is_empty());
    settle(&mut host, PaletteIntent::Add(choice("SOLUSDT"))).unwrap();
    assert_eq!(
        host.opened[0].1, "SOLUSDT",
        "the open sees the edited catalog"
    );
    assert!(host.added.contains("binance", "SOLUSDT"));
    assert!(quantick_stores::symbols_file::load(&host.catalog_path).contains("binance", "SOLUSDT"));
    let toast = settle(&mut host, PaletteIntent::Open(choice("BTCUSDT"))).unwrap();
    assert_eq!(toast.as_deref(), Some("Focused BTCUSDT \u{b7} tab 1"));
    let removal = PaletteIntent::Remove {
        feed_id: "binance".to_owned(),
        symbol: "PEPEUSDT".to_owned(),
    };
    assert_eq!(
        settle(&mut host, removal),
        Ok(None),
        "a removal keeps the palette open"
    );
}

/// An add the open would refuse adds nothing: the bar and the workspace are
/// checked before the symbol reaches the catalog.
#[test]
fn an_add_with_a_bad_bar_or_workspace_adds_nothing() {
    let mut host = Host::new();
    let choice = OpenChoice {
        feed_id: "binance".to_owned(),
        symbol: "SOLUSDT".to_owned(),
        bar: "tick".to_owned(),
        context_bars: Vec::new(),
        inherit_bar: false,
        workspace: "Default".to_owned(),
        background: false,
    };
    let refused = settle(&mut host, PaletteIntent::Add(choice.clone()));
    assert!(refused.unwrap_err().to_string().starts_with("Bars tick"));
    let elsewhere = OpenChoice {
        bar: "tick:50".to_owned(),
        context_bars: Vec::new(),
        workspace: "Nope".to_owned(),
        ..choice
    };
    assert_eq!(
        settle(&mut host, PaletteIntent::Add(elsewhere)).map_err(|error| error.to_string()),
        Err("No workspace is named Nope".to_owned())
    );
    assert!(host.added.for_feed("binance") == ["PEPEUSDT"] && host.opened.is_empty());
}

/// A replay row's Enter focuses its tab by id and opens nothing; a tab gone
/// since is refused, and so is a select the window turns down, in its words.
#[test]
fn a_focus_brings_the_tab_forward_and_opens_nothing() {
    let mut host = Host::new();
    let focus = |tab_id| PaletteIntent::Focus {
        tab_id,
        symbol: "BTCUSDT".to_owned(),
    };
    assert_eq!(
        settle(&mut host, focus(5)),
        Ok(Some("Focused BTCUSDT \u{b7} tab 1".to_owned()))
    );
    assert_eq!(host.focused, [0]);
    let closed = settle(&mut host, focus(77)).unwrap_err().to_string();
    assert_eq!(closed, "The tab showing BTCUSDT has closed");
    (host.refuses_select, host.selected) = (true, 8);
    let refused = settle(&mut host, focus(5)).unwrap_err().to_string();
    assert_eq!(refused, "market_window.missing_tab");
    assert_eq!(host.focused, [0], "neither refusal moved a tab");
    assert!(host.opened.is_empty());
}

/// With both windows on Home, a focus takes the palette's own window off it.
/// The other window, which holds the tab, leaves Home only for a tab it was
/// not showing.
#[test]
fn a_focus_takes_the_palettes_window_off_home_and_not_the_one_already_on_the_tab() {
    let rows: [(u64, &[&str], bool); 2] = [
        (8, &["home.leave", "layout.market_tab.select"], false),
        (5, &["home.leave"], true),
    ];
    for (selected, calls, holder_on_home) in rows {
        let mut host = Host::new();
        host.selected = selected;
        host.homes[0].show_home(shown(1));
        host.homes[1].show_home(shown(selected));
        let symbol = "BTCUSDT".to_owned();
        let focus = PaletteIntent::Focus { tab_id: 5, symbol };
        let (settled, ran, _) = settle_noting(&mut host, focus);
        let toast = "Focused BTCUSDT \u{b7} tab 1".to_owned();
        assert_eq!(settled, Ok(Some(toast)), "showing {selected}");
        assert_eq!(ran, calls, "showing {selected}");
        assert_eq!(host.selected, 5, "showing {selected}");
        assert_eq!(
            host.homes.map(|window| window.is_home()),
            [false, holder_on_home],
            "showing {selected}"
        );
    }
}

/// A market with no bar of its own opens naming none, so the window's rule
/// for a new tab decides, and the answer reports the bar that rule gives.
#[test]
fn a_market_without_a_bar_opens_on_the_inherited_one() {
    let mut host = Host::new();
    host.snapshot.venues[0].bar = None;
    host.snapshot.inherited_bar = Some("volume:7".to_owned());
    let answer = call::<MarketOpenInput>(
        &mut host,
        serde_json::json!({"feed": "binance", "symbol": "PEPEUSDT"}),
    )
    .unwrap();
    assert_eq!(answer["bar"], "volume:7");
    assert_eq!(host.opened[0].2, INHERITED);
}

/// Picking a kind in the footer opens it on its registry default.
#[test]
fn a_picked_bar_kind_opens_on_its_registry_default() {
    for kind in ["tick", "volume", "dollar", "imbalance", "time"] {
        let size = default_bar_size(kind);
        assert!(
            BUILTIN_BARS.parse(&format!("{kind}:{size}")).is_ok(),
            "{kind}:{size}"
        );
    }
    assert_eq!(default_bar_size("no-such-kind"), "");
}

fn switch_to(symbol: &str) -> SwitchChoice {
    SwitchChoice {
        tab_id: 5,
        feed_id: "binance".to_owned(),
        symbol: symbol.to_owned(),
        bar: None,
        workspace: None,
        add: false,
    }
}

/// A switch goes through the source switch; the bar and workspace move only
/// when the trader changed them, and a refusal leaves the tab where it was.
#[test]
fn the_palette_switches_the_tab_through_the_source_switch() {
    let mut host = Host::new();
    host.book.open_tab(5);
    let toast = settle(&mut host, PaletteIntent::Switch(switch_to("PEPEUSDT"))).unwrap();
    assert_eq!(toast.as_deref(), Some(switch_toast("PEPEUSDT").as_str()));
    assert_eq!(
        host.tab.switches,
        [("binance".to_owned(), "PEPEUSDT".to_owned())]
    );
    assert!(host.flow_bars.is_empty(), "the tab keeps its bar");
    assert_eq!(
        host.book.tab_state(5).unwrap().workspace,
        "Default",
        "and its workspace"
    );

    let mut changed = switch_to("BTCUSDT");
    (changed.bar, changed.workspace) = (Some("tick:500".to_owned()), Some("Swing".to_owned()));
    settle(&mut host, PaletteIntent::Switch(changed)).unwrap();
    assert_eq!(host.flow_bars, [(5, "tick:500".to_owned())]);
    assert_eq!(host.book.tab_state(5).unwrap().workspace, "Swing");

    for refused in [
        SwitchChoice {
            bar: Some("tick:nope".to_owned()),
            ..switch_to("PEPEUSDT")
        },
        SwitchChoice {
            workspace: Some("Nowhere".to_owned()),
            ..switch_to("PEPEUSDT")
        },
        switch_to("NOTLISTED"),
        SwitchChoice {
            tab_id: 77,
            ..switch_to("PEPEUSDT")
        },
    ] {
        assert!(settle(&mut host, PaletteIntent::Switch(refused)).is_err());
    }
    assert_eq!(host.tab.switches.len(), 2, "no refusal switched");
    assert!(host.added.for_feed("binance") == ["PEPEUSDT"]);
}

/// A switch the tab's source owner does not apply says so, naming the
/// owner's reason, and the bar and workspace picked with it stay as they were.
#[test]
fn a_switch_the_source_owner_does_not_apply_moves_no_bar_or_workspace() {
    let mut host = Host::new();
    host.book.open_tab(5);
    host.tab.answer = SourceOutcome::SnappedBack;
    let picked = SwitchChoice {
        bar: Some("tick:500".to_owned()),
        workspace: Some("Swing".to_owned()),
        ..switch_to("PEPEUSDT")
    };
    let reason = settle(&mut host, PaletteIntent::Switch(picked))
        .unwrap_err()
        .to_string();
    assert_eq!(
        reason,
        crate::contract_roll::refused_switch_toast("PEPEUSDT", SourceSwitchRefusal::SnappedBack)
    );
    assert_eq!(host.tab.market.1, "BTCUSDT", "the tab stays where it was");
    assert!(host.flow_bars.is_empty(), "the bar stays");
    assert_eq!(host.book.tab_state(5).unwrap().workspace, "Default");
}

/// A workspace picked in the palette never drops a tab's edits unasked: the
/// switch is refused before the tab, its bar or its workspace moves.
#[test]
fn a_workspace_pick_that_would_drop_edits_is_refused_before_the_switch() {
    let mut host = Host::new();
    host.book.set_autosave(false);
    host.book.open_tab(5);
    let edited = {
        let mut recipe = quantick_stores::workspaces::WorkspaceRecipe::default();
        recipe.set_setting(0, "footprint_style", None, "heatmap".into());
        recipe
    };
    host.book.observe(5, &edited).unwrap();
    let picked = SwitchChoice {
        workspace: Some("Swing".to_owned()),
        ..switch_to("PEPEUSDT")
    };
    let reason = settle(&mut host, PaletteIntent::Switch(picked))
        .unwrap_err()
        .to_string();
    let expected = quantick_control_wire::window_menu::switch_keeps_edits("Default", "Swing");
    assert_eq!(reason, expected);
    assert!(host.tab.switches.is_empty(), "the tab stays where it was");
    assert_eq!(host.book.tab_state(5).unwrap().workspace, "Default");
    assert_eq!(host.book.tab_copy(5), Some(&edited), "the edit is kept");
}

/// A window that lends no workspaces refuses a workspace pick before the tab
/// moves, rather than switching the market and failing on the workspace.
#[test]
fn a_workspace_pick_without_workspaces_is_refused_before_the_switch() {
    let mut host = Host::new();
    host.book.open_tab(5);
    host.lends_workspaces = false;
    let picked = SwitchChoice {
        workspace: Some("Swing".to_owned()),
        ..switch_to("PEPEUSDT")
    };
    let reason = settle(&mut host, PaletteIntent::Switch(picked))
        .unwrap_err()
        .to_string();
    assert_eq!(reason, crate::workspace_book::unavailable().message);
    assert!(host.tab.switches.is_empty(), "the tab stays where it was");
    assert!(host.added.for_feed("binance") == ["PEPEUSDT"]);
    assert_eq!(host.book.tab_state(5).unwrap().workspace, "Default");
}

/// With autosave on, an edit still on its way is written through first, as
/// a row's switch does: then the switch drops nothing and goes ahead.
#[test]
fn a_workspace_pick_writes_a_pending_autosave_edit_first() {
    let mut host = Host::new();
    host.book.set_autosave(true);
    host.book.open_tab(5);
    host.book.save_as(5, "Shared").unwrap();
    let edited = {
        let mut recipe = quantick_stores::workspaces::WorkspaceRecipe::default();
        recipe.set_setting(0, "footprint_style", None, "heatmap".into());
        recipe
    };
    host.book.observe(5, &edited).unwrap();
    let picked = SwitchChoice {
        workspace: Some("Swing".to_owned()),
        ..switch_to("PEPEUSDT")
    };
    settle(&mut host, PaletteIntent::Switch(picked)).unwrap();
    let shared = host.book.recipe("Shared").unwrap();
    assert_eq!(
        shared
            .setting(0, "footprint_style")
            .and_then(|style| style.as_str()),
        Some("heatmap"),
        "written"
    );
    assert_eq!(host.book.tab_state(5).unwrap().workspace, "Swing");
}

/// A bar the pane would refuse once on the new market (a deal bar: the fresh
/// timeline holds no deal count) is refused before the tab moves, so the
/// switch is never half done.
#[test]
fn a_bar_the_new_market_refuses_is_refused_before_the_switch() {
    let mut host = Host::new();
    host.book.open_tab(5);
    let refused = SwitchChoice {
        bar: Some("trades:2000".to_owned()),
        workspace: Some("Swing".to_owned()),
        ..switch_to("PEPEUSDT")
    };
    let reason = settle(&mut host, PaletteIntent::Switch(refused))
        .unwrap_err()
        .to_string();
    assert!(reason.starts_with("Bars trades:2000: "), "{reason}");
    assert!(host.tab.switches.is_empty(), "the tab stays where it was");
    assert!(host.flow_bars.is_empty());
    assert_eq!(host.book.tab_state(5).unwrap().workspace, "Default");
}

/// What the switch would refuse is asked before the add: a refused switch
/// lists nothing.
#[test]
fn a_refused_add_and_switch_adds_nothing() {
    let mut host = Host::new();
    for refused in [
        SwitchChoice {
            tab_id: 77,
            ..switch_to("SOLUSDT")
        },
        SwitchChoice {
            feed_id: "nowhere".to_owned(),
            ..switch_to("SOLUSDT")
        },
        SwitchChoice {
            bar: Some("trades:2000".to_owned()),
            ..switch_to("SOLUSDT")
        },
        SwitchChoice {
            workspace: Some("Nowhere".to_owned()),
            ..switch_to("SOLUSDT")
        },
    ] {
        let add = SwitchChoice {
            add: true,
            ..refused
        };
        assert!(settle(&mut host, PaletteIntent::Switch(add)).is_err());
    }
    assert!(
        host.added.for_feed("binance") == ["PEPEUSDT"],
        "nothing was added"
    );
    assert!(host.tab.switches.is_empty());
}

#[test]
fn an_add_and_switch_adds_first_and_a_refused_add_switches_nothing() {
    let mut host = Host::new();
    let add = |symbol: &str| SwitchChoice {
        add: true,
        ..switch_to(symbol)
    };
    assert!(settle(&mut host, PaletteIntent::Switch(add("BTCUSDT"))).is_err());
    assert!(host.tab.switches.is_empty());
    settle(&mut host, PaletteIntent::Switch(add("SOLUSDT"))).unwrap();
    assert!(host.added.contains("binance", "SOLUSDT"));
    assert!(
        host.config
            .feed("binance")
            .unwrap()
            .symbols
            .contains(&"SOLUSDT".to_owned())
    );
    assert!(quantick_stores::symbols_file::load(&host.catalog_path).contains("binance", "SOLUSDT"));
    assert_eq!(host.tab.switches.len(), 1);
}

/// An add-and-switch whose switch the source owner refuses takes its
/// addition back through the catalog's removal, the sidecar it created
/// included, and the toast names the owner's reason; the catalog's own tests
/// hold the sidecar's bytes.
#[test]
fn a_refused_switch_takes_its_addition_back() {
    let mut host = Host::new();
    let refusal = crate::market_tab::SourceRefusal::RecordingOwnsSource;
    host.tab.answer = SourceOutcome::Refused(refusal);
    let add = SwitchChoice {
        add: true,
        ..switch_to("SOLUSDT")
    };
    let reason = settle(&mut host, PaletteIntent::Switch(add))
        .unwrap_err()
        .to_string();
    let refusal = SourceSwitchRefusal::RecordingOwnsSource;
    let toast = crate::contract_roll::refused_switch_toast("SOLUSDT", refusal);
    assert_eq!(reason, toast);
    assert_eq!(host.tab.switches.len(), 1, "the owner was asked");
    assert!(!host.added.contains("binance", "SOLUSDT"), "taken back");
    let offered = &host.config.feed("binance").unwrap().symbols;
    assert!(!offered.contains(&"SOLUSDT".to_owned()));
    assert!(
        !host.catalog_path.exists(),
        "the add made no sidecar to keep"
    );
}

/// A take-back the palette's removal rule refuses is said, not hidden: the
/// toast names both refusals, and the market stays listed.
#[test]
fn a_refused_take_back_is_said_and_the_market_stays_listed() {
    let mut host = Host::new();
    let mut other = host.snapshot.open[0].clone();
    (other.tab_id, other.position, other.symbol) = (6, 2, "SOLUSDT".to_owned());
    host.snapshot.open.push(other);
    host.tab.answer = SourceOutcome::SnappedBack;
    let add = SwitchChoice {
        add: true,
        ..switch_to("SOLUSDT")
    };
    let reason = settle(&mut host, PaletteIntent::Switch(add))
        .unwrap_err()
        .to_string();
    let toast =
        crate::contract_roll::refused_switch_toast("SOLUSDT", SourceSwitchRefusal::SnappedBack);
    assert_eq!(
        reason,
        format!("{toast}; SOLUSDT stays listed: A tab is showing SOLUSDT \u{2014} close it first")
    );
    assert!(host.added.contains("binance", "SOLUSDT"));
}

/// The roll row runs the roll's own rule and act: refused with a position
/// open or once the tab moved on, rolled when flat.
#[test]
fn the_palette_rolls_through_the_roll_rule() {
    let mut host = Host::new();
    let roll = || PaletteIntent::Roll {
        tab_id: 5,
        from_symbol: "BTCUSDT".to_owned(),
    };
    host.tab.paper_open = true;
    let refused = settle(&mut host, roll()).unwrap_err().to_string();
    assert!(refused.contains("paper position"), "{refused}");
    assert!(host.tab.switches.is_empty());
    host.tab.paper_open = false;
    host.tab.answer = SourceOutcome::Refused(crate::market_tab::SourceRefusal::NoTransport);
    let refused = settle(&mut host, roll()).unwrap_err().to_string();
    let refusal = SourceSwitchRefusal::NoTransport;
    let toast = crate::contract_roll::refused_switch_toast("PEPEUSDT", refusal);
    assert_eq!(refused, toast, "a refused switch names its reason");
    assert_eq!(host.tab.market.1, "BTCUSDT");
    host.tab.answer = SourceOutcome::Applied;
    let toast = settle(&mut host, roll()).unwrap();
    assert_eq!(toast.as_deref(), Some(roll_toast("PEPEUSDT").as_str()));
    assert_eq!(host.tab.market.1, "PEPEUSDT");
    let stale = settle(&mut host, roll()).unwrap_err().to_string();
    assert!(stale.contains("no longer shows BTCUSDT"), "{stale}");
}

/// Off a contract the feed reports unlisted, the call leaves the roll the
/// status bar explains; the palette's roll leaves none, so it is not the call.
#[test]
fn the_palettes_roll_off_an_unlisted_contract_leaves_no_note_where_the_call_does() {
    use quantick_control_wire::contract_roll::{CONTRACT_ROLL_CAPABILITY_ID, ContractRollInput};
    let unlisted = || {
        let mut host = Host::new();
        host.tab.unlisted = Some("BTCUSDT".to_owned());
        host
    };
    let mut by_palette = unlisted();
    let (tab_id, from_symbol) = (5, "BTCUSDT".to_owned());
    let roll = PaletteIntent::Roll {
        tab_id,
        from_symbol: from_symbol.clone(),
    };
    settle(&mut by_palette, roll).unwrap();
    assert_eq!(by_palette.tab.market.1, "PEPEUSDT");
    assert_eq!(by_palette.tab.roll.take_rolled(), None);

    let mut by_call = unlisted();
    let mut actions = ActionRegistry::<Host, FakeAccess>::new();
    crate::contract_roll::register(&mut actions).unwrap();
    let asked = ContractRollInput {
        tab_id: WireU64::new(tab_id),
        from_symbol,
    };
    let call = Invoke::new(CommandId::new(CONTRACT_ROLL_CAPABILITY_ID), &asked);
    let action = actions.lookup(call.id, call.version).unwrap();
    let mut access = FakeAccess::with_budget(0);
    (action.handler)(
        &mut by_call,
        &mut access,
        &FakeWindow::trader(),
        &call.input,
    )
    .unwrap();
    assert_eq!(by_call.tab.market.1, "PEPEUSDT");
    let noted = Some(("BTCUSDT".to_owned(), "PEPEUSDT".to_owned()));
    assert_eq!(by_call.tab.roll.take_rolled(), noted);
}

#[test]
fn calls_without_a_palette_refuse_and_move_nothing() {
    let mut host = Host::new();
    let snapshot = listed_markets(&mut host);
    let choice = |symbol| {
        snapshot
            .choice(("binance", symbol), None, None, false)
            .unwrap()
    };
    let (pepe, btc) = (choice("PEPEUSDT"), choice("BTCUSDT"));
    host.lends_palette = false;
    assert!(listed_markets(&mut host).markets.is_empty(), "no list");
    assert!(open(&mut host, &pepe).is_err(), "open");
    assert!(open(&mut host, &btc).is_err(), "focus by open");
    assert!(remove(&mut host, "binance", "PEPEUSDT").is_err(), "remove");
    assert!(settle(&mut host, PaletteIntent::Add(pepe)).is_err(), "add");
    let (tab_id, symbol) = (5, "BTCUSDT".to_owned());
    let focus = PaletteIntent::Focus { tab_id, symbol };
    assert!(settle(&mut host, focus).is_err(), "focus");
    assert_eq!(
        show(&mut host, "", false).unwrap_err().message,
        UNAVAILABLE_MESSAGE
    );
    assert!(host.opened.is_empty() && host.focused.is_empty());
    assert!(host.palette.is_none());
    let switch = SwitchChoice {
        bar: Some("tick:77".to_owned()),
        ..switch_to("PEPEUSDT")
    };
    assert!(settle(&mut host, PaletteIntent::Switch(switch)).is_err());
    assert!(host.flow_bars.is_empty());
}

#[test]
fn a_window_without_a_palette_lends_nothing_and_refuses_showing() {
    struct Unavailable;
    impl Lend<MarketPalette> for Unavailable {
        fn lend(&mut self) -> Option<Box<dyn MarketPaletteOwner + '_>> {
            None
        }
    }
    let mut host = Unavailable;
    assert!(listed_markets(&mut host).markets.is_empty());
    assert!(Lend::<MarketPalette>::lend(&mut host).is_none());
}

/// What the sidecar file holds now.
fn sidecar(host: &Host) -> quantick_stores::symbols_file::AddedSymbols {
    quantick_stores::symbols_file::load(&host.catalog_path)
}

/// Each refusal names the catalog's reason, leaves the list as it was and
/// writes no sidecar; the add that lands is in the file and the feed's list.
#[test]
fn an_add_lands_in_the_sidecar_and_a_refused_one_writes_nothing() {
    let mut host = Host::new();
    let add_symbol = |host: &mut Host, feed: &str, symbol: &str| {
        call::<CatalogAddInput>(host, serde_json::json!({"feed": feed, "symbol": symbol}))
    };
    for (row, feed, symbol, reason) in [
        ("config-declared", "binance", "BTCUSDT", "already offers"),
        ("added before", "binance", "PEPEUSDT", "already offers"),
        ("invalid", "binance", " SOLUSDT", "whitespace"),
        ("empty", "binance", "", "empty symbol"),
        ("unknown feed", "kraken", "SOLUSDT", "not a configured feed"),
    ] {
        let refused = add_symbol(&mut host, feed, symbol).unwrap_err().message;
        assert!(refused.contains(reason), "{row}: {refused}");
        assert_eq!(host.added.for_feed("binance"), ["PEPEUSDT"], "{row}");
        assert!(sidecar(&host).for_feed("binance").is_empty(), "{row}");
    }

    let added = add_symbol(&mut host, "binance", "SOLUSDT").unwrap();

    assert_eq!(
        added,
        serde_json::json!({"feed": "binance", "symbol": "SOLUSDT"})
    );
    assert!(sidecar(&host).contains("binance", "SOLUSDT"));
    assert!(
        (host.config.feed("binance").unwrap().symbols.iter()).any(|symbol| symbol == "SOLUSDT"),
        "feed.status lists it"
    );
    assert!(host.opened.is_empty(), "an add opens no tab");
    let repeated = add_symbol(&mut host, "binance", "SOLUSDT").unwrap_err();
    assert!(repeated.message.contains("already offers"), "{repeated:?}");
}

/// A Durable edit whose sidecar write does not land answers no plain ok:
/// the catalog's code for its cause, retryable only when the write itself
/// failed.
#[test]
fn a_catalog_edit_whose_sidecar_write_fails_is_refused_with_its_code() {
    let rows = [
        (
            CatalogRefusal::WriteFailed("failed".into()),
            true,
            CATALOG_WRITE_FAILED_CODE,
        ),
        (
            CatalogRefusal::WritesRefused("off".into()),
            false,
            CATALOG_WRITES_REFUSED_CODE,
        ),
    ];
    for (refusal, retryable, code) in rows {
        let error = catalog_refusal(refusal);
        assert_eq!(error.code.as_str(), codes::CAPABILITY_UNAVAILABLE, "{code}");
        assert_eq!(error.retryable, retryable, "{code}");
        assert_eq!(
            error.context.details,
            Some(serde_json::json!({"code": code})),
            "{code}"
        );
    }
}

fn list(host: &mut Host, value: Value) -> Result<Value, ControlError> {
    call::<MarketListInput>(host, value)
}

/// The rows of `answer`'s groups as `(heading, symbol)`.
fn listed_rows(answer: &Value) -> Vec<(String, String)> {
    let groups = answer["groups"].as_array().unwrap();
    (groups.iter())
        .flat_map(|group| {
            let heading = group["heading"].as_str().unwrap().to_owned();
            let rows = group["rows"].as_array().unwrap().clone();
            rows.into_iter()
                .map(move |row| (heading.clone(), row["symbol"].as_str().unwrap().to_owned()))
        })
        .collect()
}

#[test]
fn a_list_browses_ranks_flags_user_added_and_says_open_tab() {
    let mut host = Host::new();
    let browse = list(&mut host, serde_json::json!({})).unwrap();
    assert_eq!(
        listed_rows(&browse),
        [
            ("Recent".to_owned(), "BTCUSDT".to_owned()),
            ("Binance".to_owned(), "PEPEUSDT".to_owned())
        ]
    );
    let btc = &browse["groups"][0]["rows"][0];
    assert_eq!(
        btc["status"],
        serde_json::json!({"state": "open_tab", "tab": 1})
    );
    assert_eq!(
        (&btc["kind"], &btc["user_added"], &btc["bar"]),
        (
            &serde_json::json!("live"),
            &serde_json::json!(false),
            &serde_json::json!("tick:50")
        )
    );
    let pepe = &browse["groups"][1]["rows"][0];
    assert_eq!(pepe["user_added"], true);
    assert_eq!(pepe["status"], serde_json::json!({"state": "live"}));
    assert_eq!(
        (&browse["row_count"], &browse["truncated"]),
        (&serde_json::json!("2"), &serde_json::json!(false))
    );

    let found = list(&mut host, serde_json::json!({"query": " pepe "})).unwrap();
    assert_eq!(
        listed_rows(&found),
        [("Markets".to_owned(), "PEPEUSDT".to_owned())]
    );
    let unmatched = list(&mut host, serde_json::json!({"query": "SOLUSDT"})).unwrap();
    let add = &unmatched["groups"][0]["rows"][0];
    assert_eq!(
        (&add["symbol"], &add["status"]),
        (
            &serde_json::json!("SOLUSDT"),
            &serde_json::json!({"state": "add"})
        )
    );
    assert!(
        host.added.for_feed("binance") == ["PEPEUSDT"],
        "a list adds nothing"
    );
}

#[test]
fn a_command_query_and_a_window_without_a_palette_are_refused() {
    let mut host = Host::new();
    let refused = list(&mut host, serde_json::json!({"query": " > layout"})).unwrap_err();
    assert!(refused.message.contains("commands"), "{refused:?}");
    host.lends_palette = false;
    let refused = list(&mut host, serde_json::json!({})).unwrap_err();
    assert_eq!(refused.message, UNAVAILABLE_MESSAGE);
    let refused = call::<CatalogAddInput>(
        &mut host,
        serde_json::json!({"feed": "binance", "symbol": "SOLUSDT"}),
    );
    assert_eq!(refused.unwrap_err().message, UNAVAILABLE_MESSAGE);
    assert!(sidecar(&host).for_feed("binance").is_empty());
}

/// A venue with more markets than one answer carries lists the first ones
/// and counts the rest.
#[test]
fn a_long_list_is_capped_and_counted() {
    let mut host = Host::new();
    let symbols: Vec<String> = (0..MAX_LISTED_MARKETS + 5)
        .map(|n| format!("S{n}USDT"))
        .collect();
    let symbols: Vec<&str> = symbols.iter().map(String::as_str).collect();
    host.config = crate::test_support::fake_config(&[("binance", &symbols, &[])]);
    host.config.merge_added_symbols(&host.added);

    let answer = list(&mut host, serde_json::json!({"query": "usdt"})).unwrap();

    assert_eq!(listed_rows(&answer).len(), MAX_LISTED_MARKETS);
    assert_eq!(
        answer["row_count"],
        (MAX_LISTED_MARKETS + 5 + 1).to_string(),
        "PEPEUSDT too"
    );
    assert_eq!(answer["truncated"], true);
}

/// Each palette command id reaches the call it names, and the trader's hand
/// journals the row an agent's call does, as `HumanUi`: only the palette
/// coming up journals one.
#[test]
fn each_palette_command_invokes_its_call_and_a_hand_journals_the_agents_row() {
    use quantick_control::envelope::ActorKind;
    use quantick_control_host::journal::NewEvent;
    use quantick_control_wire::command::Invoke;
    use quantick_control_wire::market_palette::show_palette;
    let mut actions = ActionRegistry::<Host, FakeAccess>::new();
    register(&mut actions).unwrap();
    let market = |symbol: &str| (String::from("binance"), symbol.to_owned());
    let open = MarketOpenInput {
        feed: "binance".to_owned(),
        symbol: "BTCUSDT".to_owned(),
        bar: None,
        workspace: None,
        background: false,
    };
    let (feed, symbol) = market("SOLUSDT");
    let add = CatalogAddInput { feed, symbol };
    let (feed, symbol) = market("PEPEUSDT");
    let remove = CatalogRemoveInput { feed, symbol };
    let query = String::from("btc");
    type Row = (Invoke, &'static str, fn(&Host) -> bool);
    let rows: [Row; 5] = [
        (Invoke::new(OPEN_COMMAND, &open), "market.open", |host| {
            host.focused == [0]
        }),
        (show_palette(true), "market.palette.open", |host| {
            host.palette == Some((String::new(), true))
        }),
        (
            Invoke::new(CATALOG_ADD_COMMAND, &add),
            "catalog.add",
            |host| host.added.contains("binance", "SOLUSDT"),
        ),
        (
            Invoke::new(CATALOG_REMOVE_COMMAND, &remove),
            "catalog.remove",
            |host| !host.added.contains("binance", "PEPEUSDT"),
        ),
        (
            Invoke::new(LIST_COMMAND, &MarketListInput { query }),
            "market.list",
            |host| host.opened.is_empty() && host.palette.is_none(),
        ),
    ];
    for (call, names, moved) in rows {
        assert_eq!(call.id, names);
        let action = actions.lookup(call.id, call.version).unwrap();
        assert_eq!(action.descriptor.id.as_str(), names);
        let [agent, hand] = [FakeWindow::assistant(), FakeWindow::trader()].map(|actor| {
            let (mut host, mut access) = (Host::new(), FakeAccess::with_budget(0));
            let answer = (action.handler)(&mut host, &mut access, &actor, &call.input);
            assert!(moved(&host), "{names}: the call it names ran");
            (answer.unwrap(), access.events)
        });
        let row = |event: &NewEvent| {
            let kind = event.actor.as_ref().map(|actor| actor.kind);
            let named = (event.module_id.clone(), event.kind.clone());
            ((named, event.payload.clone()), kind)
        };
        let (agent_rows, hand_rows): (Vec<_>, Vec<_>) = (
            agent.1.iter().map(row).collect(),
            hand.1.iter().map(row).collect(),
        );
        assert_eq!(agent.0, hand.0, "{names}: one answer");
        assert_eq!(
            agent_rows.len(),
            usize::from(names == "market.palette.open")
        );
        assert_eq!(agent_rows.len(), hand_rows.len(), "{names}");
        for (agent, hand) in agent_rows.iter().zip(&hand_rows) {
            assert_eq!(agent.0, hand.0, "{names}: the agent's row");
            assert_eq!(
                (agent.1, hand.1),
                (Some(ActorKind::Agent), Some(ActorKind::HumanUi))
            );
        }
    }
}

/// Each palette act runs the calls that say exactly it, in order; a roll runs
/// none. Only a switch that landed journals, the row an
/// agent's `tab.market.set` writes, as `HumanUi`.
#[test]
fn each_palette_act_runs_its_calls_and_only_a_switch_journals() {
    let choice = |symbol: &str| OpenChoice {
        feed_id: "binance".to_owned(),
        symbol: symbol.to_owned(),
        bar: "tick:50".to_owned(),
        context_bars: Vec::new(),
        inherit_bar: false,
        workspace: "Default".to_owned(),
        background: false,
    };
    let add = SwitchChoice {
        add: true,
        ..switch_to("SOLUSDT")
    };
    let symbol = String::from("PEPEUSDT");
    let remove = PaletteIntent::Remove {
        feed_id: "binance".to_owned(),
        symbol,
    };
    let (tab_id, btc) = (5, String::from("BTCUSDT"));
    let focus = PaletteIntent::Focus {
        tab_id,
        symbol: btc.clone(),
    };
    let roll = PaletteIntent::Roll {
        tab_id,
        from_symbol: btc,
    };
    let rows: [(PaletteIntent, &[&str], usize); 8] = [
        (PaletteIntent::Open(choice("PEPEUSDT")), &["market.open"], 0),
        (
            PaletteIntent::Add(choice("SOLUSDT")),
            &["catalog.add", "market.open"],
            0,
        ),
        (remove, &["catalog.remove"], 0),
        (
            PaletteIntent::Switch(switch_to("PEPEUSDT")),
            &["tab.market.set"],
            1,
        ),
        (
            PaletteIntent::Switch(switch_to("BTCUSDT")),
            &["tab.market.set"],
            0,
        ),
        (
            PaletteIntent::Switch(add),
            &["catalog.add", "tab.market.set"],
            1,
        ),
        (focus, &["home.leave", "layout.market_tab.select"], 0),
        (roll, &[], 0),
    ];
    for (intent, calls, journaled) in rows {
        let mut host = Host::new();
        let (settled, ran, access) = settle_noting(&mut host, intent.clone());
        assert!(settled.is_ok(), "{intent:?}: {settled:?}");
        assert_eq!(ran, calls, "{intent:?}");
        assert_eq!(access.events.len(), journaled, "{intent:?}");
        for event in access.events {
            let kind = event.actor.map(|actor| actor.kind);
            assert_eq!(
                (event.kind.as_str(), kind),
                (
                    crate::feed_source::FEED_SOURCE_EVENT_KIND,
                    Some(quantick_control::envelope::ActorKind::HumanUi)
                )
            );
        }
    }
}

/// A market that names no bar opens on the inherited one, and its toast
/// names the bar the open answered.
#[test]
fn a_pick_without_a_bar_leaves_the_bar_to_the_new_tab() {
    let mut host = Host::new();
    host.snapshot.venues[0].bar = None;
    host.snapshot.inherited_bar = Some("volume:7".to_owned());
    let picked = listed_markets(&mut host)
        .choice(("binance", "PEPEUSDT"), None, None, true)
        .unwrap();
    assert!(picked.inherit_bar);
    let toast = open_toast(&picked, None);
    assert_eq!(
        settle(&mut host, PaletteIntent::Open(picked)),
        Ok(Some(toast))
    );
    assert_eq!(host.opened[0].2, INHERITED);
}
