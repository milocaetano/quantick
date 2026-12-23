use super::*;
use crate::scratch::ScratchDir;
use quantick_workspace::layout_document::parse;
use quantick_workspace::market_settings::{DrawingKey, MarketKey, PaneRole};

const LEGACY: &str = include_str!("../../workspace/fixtures/market-settings/legacy-layouts.toml");

fn asset(_venue: &str, symbol: &str) -> String {
    if symbol.starts_with("WIN") {
        "WIN*".to_owned()
    } else {
        symbol.to_owned()
    }
}

struct Home {
    _dir: ScratchDir,
    market: PathBuf,
    layouts: PathBuf,
}

fn home(name: &str) -> Home {
    let dir = ScratchDir::new(name);
    let market = dir.join(MARKET_SETTINGS_FILE);
    let layouts = dir.join(layouts::LAYOUTS_FILE);
    std::fs::write(&layouts, LEGACY).unwrap();
    Home {
        _dir: dir,
        market,
        layouts,
    }
}

#[test]
fn a_first_open_keeps_the_old_file_then_moves_the_drawings_to_disk() {
    let home = home("market-first-open");
    let mut book = parse(LEGACY).unwrap();
    let opened = open(&home.market, &home.layouts, &mut book, asset);
    assert_eq!(opened.report.moved, 8);
    assert!(!opened.blocked && !opened.layouts_blocked);
    assert_eq!(
        std::fs::read_to_string(backup_path(&home.layouts)).unwrap(),
        LEGACY,
        "the first copy, byte for byte"
    );
    let on_disk = parse(&std::fs::read_to_string(&home.layouts).unwrap()).unwrap();
    assert!(!on_disk.has_legacy_drawings());
    let reread = parse_settings(&std::fs::read_to_string(&home.market).unwrap()).unwrap();
    assert_eq!(reread, opened.settings);
}

#[test]
fn first_run_workspace_seeding_never_claims_unknown_legacy_drawings() {
    let home = home("market-first-workspace-scope");
    let mut layouts = open_layout_store(
        parse(LEGACY).unwrap(),
        home.layouts.clone(),
        false,
        home.market.clone(),
        std::rc::Rc::new(asset),
    );
    let original = layouts.market().settings().clone();
    let mut workspaces = crate::workspaces::WorkspaceBookStore::open_beside(&home.layouts);
    let now = Instant::now();
    workspaces.bind_drawings(&mut layouts, now);
    assert_eq!(layouts.market().settings(), &original);
    workspaces
        .book_mut()
        .seed_first_run(vec![crate::workspaces::SeedTab {
            tab: 1,
            layout: Some("Desk".to_owned()),
            symbol: "WIN*".to_owned(),
            live: crate::workspaces::WorkspaceRecipe::default(),
        }]);
    workspaces.persist_drawings(&mut layouts, now, true);
    assert_eq!(layouts.market().settings(), &original);
    let saved = parse_settings(&std::fs::read_to_string(&home.market).unwrap()).unwrap();
    assert_eq!(saved, original);
    assert!(saved.keys().all(|key| key.scope.is_none()));
}

#[test]
fn a_second_open_finds_nothing_to_move() {
    let home = home("market-second-open");
    let mut book = parse(LEGACY).unwrap();
    let first = open(&home.market, &home.layouts, &mut book, asset);
    let mut again = parse(&std::fs::read_to_string(&home.layouts).unwrap()).unwrap();
    let second = open(&home.market, &home.layouts, &mut again, asset);
    assert_eq!(second.report, AbsorbReport::default());
    assert_eq!(second.settings, first.settings);
}

/// The launch that wrote the store and died before rewriting the layouts.
#[test]
fn a_launch_that_died_between_the_writes_duplicates_nothing() {
    let home = home("market-crash");
    let mut book = parse(LEGACY).unwrap();
    let first = open(&home.market, &home.layouts, &mut book, asset);
    std::fs::write(&home.layouts, LEGACY).unwrap();
    let mut again = parse(LEGACY).unwrap();
    let second = open(&home.market, &home.layouts, &mut again, asset);
    assert_eq!(second.settings, first.settings);
    assert_eq!((second.report.moved, second.report.already_held), (0, 8));
}

/// The store cannot be written: the layouts keep the only durable copy.
#[test]
fn a_market_file_that_cannot_be_written_leaves_the_layouts_alone() {
    let home = home("market-unwritable");
    let nowhere = home
        .market
        .with_file_name("no-such-folder")
        .join(MARKET_SETTINGS_FILE);
    let mut book = parse(LEGACY).unwrap();
    let opened = open(&nowhere, &home.layouts, &mut book, asset);
    assert!(opened.layouts_blocked);
    assert_eq!(std::fs::read_to_string(&home.layouts).unwrap(), LEGACY);
    assert_eq!(
        opened.settings.drawing_count(),
        8,
        "still shown this session"
    );
}

#[test]
fn a_broken_market_file_is_set_aside_and_never_written_over() {
    let home = home("market-broken");
    crate::versioned_store::fixture::assert_kept_through_a_save(
        &home.market,
        |path| {
            let opened = open(path, &home.layouts, &mut LayoutBook::default(), asset);
            assert!(!opened.blocked);
            assert_eq!(opened.settings, MarketSettings::default());
        },
        |path| assert!(save(path, &MarketSettings::default()).is_ok()),
    );
}

/// An old export landing on a cockpit already migrated adds its marks to
/// the markets instead of replacing them.
#[test]
fn an_old_export_lands_in_the_markets_and_the_first_backup_stands() {
    let home = home("market-old-export");
    let mut settings = MarketSettings::default();
    let key = DrawingKey {
        scope: None,
        market: MarketKey {
            venue: "binance".to_owned(),
            asset: "ETHUSDT".to_owned(),
        },
        role: PaneRole::Flow,
    };
    let mut own = parse(LEGACY).unwrap();
    settings.absorb(&mut own, asset);
    let before = settings.drawing_count();
    assert!(settings.drawings(&key).is_empty());
    std::fs::write(backup_path(&home.layouts), "first").unwrap();
    let exported = LEGACY.replace("Force Bar Only", "From the export");
    let mut book = parse(&exported).unwrap();
    let (report, blocked) = migrate(
        &mut settings,
        false,
        &home.market,
        &home.layouts,
        &mut book,
        asset,
    );
    assert!(!blocked);
    assert_eq!(report.moved, 3, "only the renamed layout's entries are new");
    assert_eq!(settings.drawing_count(), before + 3);
    assert_eq!(
        std::fs::read_to_string(backup_path(&home.layouts)).unwrap(),
        "first"
    );
}

/// A store that may not be written stays unwritten when an old export lands.
#[test]
fn an_import_never_writes_over_a_blocked_market_file() {
    let home = home("market-blocked-import");
    std::fs::write(&home.market, "the trader's only copy").unwrap();
    let mut market = MarketSettingsStore::new(MarketSettings::default(), home.market.clone(), true);
    let mut book = parse(LEGACY).unwrap();
    assert!(reload(&mut market, false, &home.layouts, &mut book));
    assert_eq!(
        std::fs::read_to_string(&home.market).unwrap(),
        "the trader's only copy"
    );
    assert_eq!(std::fs::read_to_string(&home.layouts).unwrap(), LEGACY);
    assert!(market.is_blocked(), "and it stays blocked");
}

/// The layouts cannot be rewritten: not durable, and this session says so.
#[test]
fn layouts_that_cannot_be_rewritten_block_the_session() {
    let home = home("market-layouts-unwritable");
    let nowhere = home
        .layouts
        .with_file_name("no-such-folder")
        .join(layouts::LAYOUTS_FILE);
    let mut book = parse(LEGACY).unwrap();
    let opened = open(&home.market, &nowhere, &mut book, asset);
    assert!(opened.layouts_blocked);
    assert!(!opened.blocked);
}

/// Two held sets, the flow chart's and a context chart's, each with one level.
const TWO_SETS: &str = "version = 1\n\n[[drawings]]\nvenue = \"mt5\"\nasset = \"WIN*\"\nrole = \"flow\"\n\n[[drawings.items]]\ntool = \"horizontal-line\"\nband = { axis = \"price\" }\ncolor = [255, 200, 0, 255]\nwidth_px = 1.5\nfill_alpha = 0\npoints = [{ time_ms = 1000, price = 1.5, bar = 3.0 }]\n\n[[drawings]]\nvenue = \"mt5\"\nasset = \"WIN*\"\nrole = \"context:time:5m\"\n\n[[drawings.items]]\ntool = \"horizontal-line\"\nband = { axis = \"price\" }\ncolor = [255, 200, 0, 255]\nwidth_px = 1.5\nfill_alpha = 0\npoints = [{ time_ms = 1000, price = 2.5, bar = 3.0 }]\n";

fn win(role: PaneRole) -> DrawingKey {
    DrawingKey {
        scope: None,
        market: MarketKey {
            venue: "mt5".to_owned(),
            asset: "WIN*".to_owned(),
        },
        role,
    }
}

/// A held store over an empty file whose memory holds both sets.
fn held_with_two_sets(path: PathBuf) -> (MarketSettingsStore, DrawingKey, DrawingKey) {
    let mut market = MarketSettingsStore::new(MarketSettings::default(), path, false);
    market.set_held(true);
    let drawn = parse_settings(TWO_SETS).unwrap();
    let (flow, time) = (
        win(PaneRole::Flow),
        win(PaneRole::Context {
            bars: "time:5m".to_owned(),
        }),
    );
    for key in [&flow, &time] {
        market.settings_mut().restore(&drawn, key);
    }
    market.mark_changed(std::time::Instant::now());
    (market, flow, time)
}

/// Saving tab A writes A's sets only: tab B's held set is not on disk and
/// stays held, so B's Close without saving can still drop it.
#[test]
fn a_tab_s_save_writes_only_its_own_sets() {
    let home = home("market-commit-keys");
    let (mut market, flow, time) = held_with_two_sets(home.market.clone());
    assert_eq!(commit(&mut market, std::slice::from_ref(&flow)), Ok(true));
    let on_disk = parse_settings(&std::fs::read_to_string(&home.market).unwrap()).unwrap();
    assert_eq!(on_disk.drawings(&flow).len(), 1);
    assert!(
        on_disk.drawings(&time).is_empty(),
        "B's set is not committed"
    );
    assert_eq!(market.held_changes([&time]), 1, "and still held");
    assert!(market.discard(std::slice::from_ref(&time), &[]));
    assert!(market.settings().drawings(&time).is_empty(), "dropped");
    assert_eq!(commit(&mut market, std::slice::from_ref(&flow)), Ok(false));
}

/// A Save whose write fails says so and moves no baseline: the held set
/// stays counted, so the mark stays lit.
#[test]
fn a_save_that_cannot_write_fails_and_keeps_the_mark() {
    let home = home("market-commit-fails");
    let nowhere = home
        .market
        .with_file_name("no-such-folder")
        .join(MARKET_SETTINGS_FILE);
    let (mut market, flow, _) = held_with_two_sets(nowhere);
    let failed = commit(&mut market, std::slice::from_ref(&flow));
    assert!(failed.is_err(), "{failed:?}");
    assert_eq!(market.held_changes([&flow]), 1, "nothing reads as saved");
    market.set_blocked(true);
    assert!(commit(&mut market, std::slice::from_ref(&flow)).is_err());
}

/// The debounced write that fails is owed again instead of reading saved.
#[test]
fn a_debounced_write_that_fails_is_owed_again() {
    let home = home("market-act-on-fails");
    let nowhere = home
        .market
        .with_file_name("no-such-folder")
        .join(MARKET_SETTINGS_FILE);
    let (mut market, flow, _) = held_with_two_sets(nowhere);
    market.set_held(false);
    let now = std::time::Instant::now();
    act_on(&mut market, LayoutSave::Write, None, now);
    assert!(market.is_dirty());
    assert!(market.owes_write());
    market.set_held(true);
    assert_eq!(market.held_changes([&flow]), 1);
}

#[test]
fn validation_is_the_parser_s() {
    assert!(validate("version = 1\n").is_ok());
    assert!(
        validate("version = 99\n")
            .unwrap_err()
            .to_string()
            .contains("99")
    );
}
