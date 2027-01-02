use super::*;
use crate::Model as _;
use quantick_replay::{SessionDate, UtcOffset};

fn library(days: &[&str]) -> Library {
    Library {
        root: PathBuf::from("recordings"),
        sessions: days
            .iter()
            .map(|day| SessionEntry {
                path: PathBuf::from(format!("recordings/WINJ26/{day}.csv")),
                symbol: "WINJ26".to_owned(),
                date: SessionDate::parse(day),
                size_bytes: 50,
                timezone: UtcOffset::UTC,
                timezone_declared: true,
                side_source: None,
                has_quotes: false,
                notes: Vec::new(),
                provider: None,
                has_context: false,
                holed: false,
            })
            .collect(),
        problems: Vec::new(),
    }
}

#[test]
fn replay_browser_choice_and_staging_have_one_owner() {
    let mut state = State::default();
    assert!(!state.browser_open);
    assert_eq!(state.speed, 1.0);
    assert!(!state.autoplay, "a recording starts paused");
    assert!(state.day_before, "yesterday comes unless it was turned off");
    assert!(state.library.is_none());
    assert!(state.loading.is_none());
    assert!(
        state.folder.is_empty(),
        "a default model does not resolve a home"
    );
    Model::update(
        &mut state,
        Intent::Initialize {
            folder: "scratch".into(),
            stored: Some("standing".into()),
            day_before: Some(true),
        },
    );
    assert_eq!(
        state.folder, "scratch",
        "the host supplies the run's resolved folder"
    );
    assert_eq!(state.stored.as_deref(), Some("standing"));
    assert_eq!(
        Model::update(&mut state, Intent::SetFolderDraft("  chosen  ".into())),
        Effects::default()
    );
    let chosen = Model::update(&mut state, Intent::ChooseFolder);
    assert_eq!(
        chosen.local,
        Some(LocalEffect::Scan {
            folder: "chosen".into()
        })
    );
    assert_eq!(chosen.folder_change, Some(Some("chosen".into())));
    assert_eq!(
        Model::update(&mut state, Intent::ChooseFolder).folder_change,
        Some(Some("chosen".into())),
        "the same folder chosen again is written again"
    );
    assert_eq!(
        Model::update(&mut state, Intent::SetDayBefore(false)).day_before_change,
        Some(false)
    );
    assert_eq!(
        Model::update(&mut state, Intent::StageDayBefore(true)),
        Effects::default()
    );
    assert!(state.day_before);
    assert_eq!(state.day_before_stored, Some(false));
    Model::update(&mut state, Intent::SetFolderDraft(String::new()));
    assert_eq!(
        Model::update(&mut state, Intent::ChooseFolder).folder_change,
        Some(None),
        "an empty field forgets the pick"
    );
}

#[test]
fn one_pass_keeps_its_last_choices_and_its_first_loaded_session() {
    let mut pass = Effects::default();
    for (folder, day, speed) in [("first", true, 1.0), ("last", false, 2.0)] {
        pass.merge(Effects {
            open_loaded: Some((speed, day)),
            folder_change: Some(Some(folder.into())),
            day_before_change: Some(day),
            ..Effects::default()
        });
    }
    pass.merge(Effects::default());
    let expected = Effects {
        open_loaded: Some((1.0, true)),
        folder_change: Some(Some("last".into())),
        day_before_change: Some(false),
        ..Effects::default()
    };
    assert_eq!(pass, expected, "a later quiet update drops nothing");
}

#[test]
fn replay_scan_completion_preserves_requested_selection() {
    let mut state = State::default();
    assert_eq!(
        Model::update(&mut state, Intent::Rescan).folder_change,
        None,
        "scanning is never a standing folder choice"
    );
    let scanned = library(&["20260313", "20260316"]);
    let sessions = scanned.sessions.as_ptr();
    assert_eq!(
        Model::update(&mut state, Intent::ScanCompleted(scanned)),
        Effects::default()
    );
    assert_eq!(
        state.library.as_ref().unwrap().sessions.as_ptr(),
        sessions,
        "the scan payload moves into its sole owner"
    );
    assert_eq!(
        state.selected,
        Some(0),
        "ordinary scans pick the oldest first"
    );
    assert_eq!(
        Model::update(&mut state, Intent::SelectDay("2026-03-16".into())).selected_day,
        Some(true)
    );
    assert_eq!(state.selected, Some(1));
    assert_eq!(
        Model::update(&mut state, Intent::SelectDay("2026-03-14".into())).selected_day,
        Some(false)
    );
    assert_eq!(
        state.selected,
        Some(1),
        "a select_day miss keeps the previous pick"
    );
    Model::update(&mut state, Intent::DownloadRefreshed);
    Model::update(
        &mut state,
        Intent::ScanCompleted(library(&["20260312", "20260313", "20260316"])),
    );
    assert_eq!(
        state.selected,
        Some(2),
        "batch refresh follows the same path after its index moves"
    );
    let downloaded = PathBuf::from("recordings/WINJ26/20260313.csv");
    assert!(
        Model::update(&mut state, Intent::Downloaded(downloaded))
            .local
            .is_some()
    );
    assert_eq!(
        Model::update(
            &mut state,
            Intent::ScanCompleted(library(&["20260312", "20260313", "20260316"]))
        ),
        Effects::default()
    );
    assert_eq!(
        state.selected,
        Some(1),
        "final download picks the downloaded path"
    );
    let missed = Model::update(
        &mut state,
        Intent::AutostartSelection {
            speed: 4.0,
            day: Some("2026-03-14".into()),
            play: true,
        },
    );
    assert!(!missed.load_started);
    assert!(missed.local.is_none());
    assert!(state.browser_open);
    assert_eq!(
        state.selected, None,
        "an autostart miss cannot leave a different recording armed"
    );
    Model::update(&mut state, Intent::Select(1));
    assert_eq!(state.selected, Some(1));
    let missing = Library {
        root: PathBuf::from("missing-recordings"),
        problems: vec![quantick_replay::library::Problem {
            path: None,
            kind: quantick_replay::library::ProblemKind::FolderMissing,
            detail: "recordings folder does not exist".into(),
        }],
        ..library(&[])
    };
    assert_eq!(
        Model::update(&mut state, Intent::ScanCompleted(missing)),
        Effects::default()
    );
    assert_eq!(state.selected, None);
    let missing = state.library.as_ref().unwrap();
    assert!(missing.sessions.is_empty());
    assert_eq!(missing.root, PathBuf::from("missing-recordings"));
    assert_eq!(missing.problems.len(), 1);
    assert_eq!(
        missing.problems[0].kind,
        quantick_replay::library::ProblemKind::FolderMissing
    );
    assert_eq!(missing.problems[0].path, None);
    assert_eq!(
        missing.problems[0].detail,
        "recordings folder does not exist"
    );
}

#[test]
fn replay_load_replacement_captures_day_before_and_uses_completion_options() {
    let mut state = State::default();
    Model::update(
        &mut state,
        Intent::ScanCompleted(library(&["20260313", "20260316"])),
    );
    Model::update(&mut state, Intent::SetOpen(true));
    let first = Model::update(&mut state, Intent::LoadSelected);
    assert_eq!(
        first.local,
        Some(LocalEffect::Load {
            path: PathBuf::from("recordings/WINJ26/20260313.csv"),
            day_before: true
        })
    );
    Model::update(&mut state, Intent::SetDayBefore(false));
    Model::update(&mut state, Intent::Select(1));
    let replacement = Model::update(&mut state, Intent::LoadSelected);
    assert_eq!(
        replacement.local,
        Some(LocalEffect::Load {
            path: PathBuf::from("recordings/WINJ26/20260316.csv"),
            day_before: false
        })
    );
    assert!(
        replacement.load_started,
        "a double click replaces an in-flight request"
    );
    assert_eq!(
        Model::update(&mut state, Intent::LoadStarted),
        Effects::default(),
        "a terminal receipt cannot start more IO"
    );
    Model::update(&mut state, Intent::SetSpeed(8.0));
    Model::update(&mut state, Intent::SetAutoplay(true));
    let completed = Model::update(&mut state, Intent::LoadCompleted(Ok(())));
    assert_eq!(
        completed.open_loaded,
        Some((8.0, true)),
        "speed and autoplay are chosen at completion"
    );
    assert!(completed.local.is_none());
    assert!(state.loading.is_none());
    assert!(
        !state.browser_open,
        "success closes the browser before painting"
    );
    Model::update(&mut state, Intent::SetOpen(true));
    Model::update(&mut state, Intent::LoadSelected);
    let failed = Model::update(
        &mut state,
        Intent::LoadCompleted(Err("loader disconnected".into())),
    );
    assert_eq!(failed, Effects::default());
    assert!(state.loading.is_none());
    assert!(state.browser_open);
    assert_eq!(state.error.as_deref(), Some("loader disconnected"));
}

#[test]
fn replay_picker_and_arrival_request_one_local_operation() {
    let mut state = State::default();
    assert_eq!(
        Model::update(&mut state, Intent::OpenBrowser),
        Effects::default(),
        "no configured folder scans nothing"
    );
    assert!(state.browser_open);
    assert!(state.library.is_none());
    Model::update(&mut state, Intent::SetFolderDraft("recordings".into()));
    assert!(
        Model::update(&mut state, Intent::OpenBrowser)
            .local
            .is_some()
    );
    Model::update(&mut state, Intent::ScanCompleted(library(&[])));
    assert_eq!(
        Model::update(&mut state, Intent::OpenBrowser),
        Effects::default(),
        "cached library prevents repeated scans"
    );
    assert!(matches!(
        Model::update(&mut state, Intent::PickFolder).local,
        Some(LocalEffect::PickFolder { .. })
    ));
    assert_eq!(
        Model::update(&mut state, Intent::PickerStarted),
        Effects::default()
    );
    assert_eq!(
        Model::update(&mut state, Intent::PickFolder),
        Effects::default(),
        "one native dialog at a time"
    );
    assert_eq!(
        Model::update(&mut state, Intent::PickerCompleted(None)),
        Effects::default()
    );
    assert!(!state.picker_pending);
    let picked = Model::update(&mut state, Intent::PickerCompleted(Some("selected".into())));
    assert!(matches!(picked.local, Some(LocalEffect::Scan { .. })));
    assert_eq!(picked.folder_change, Some(Some("selected".into())));
    assert_eq!(state.stored.as_deref(), Some("selected"));
    assert!(matches!(
        Model::update(&mut state, Intent::LookUp("WINJ26".into())).local,
        Some(LocalEffect::LookUp { .. })
    ));
    assert!(state.browser_open, "a look-up shows the page");
    Model::update(&mut state, Intent::ScanCompleted(library(&["20260313"])));
    let path = state.library.as_ref().unwrap().sessions[0].path.clone();
    let played = Model::update(&mut state, Intent::Play(path.clone()));
    assert!(state.autoplay, "Play plays");
    assert!(matches!(played.local, Some(LocalEffect::Load { path: asked, .. }) if asked == path));
}

#[test]
fn replay_offerings_rebuild_only_for_changed_borrowed_inputs_or_scan() {
    let mut state = State::default();
    Model::update(&mut state, Intent::ScanCompleted(library(&["20260313"])));
    let listed = [
        ("a", "WINQ26"),
        ("a", "WINV26"),
        ("b", "WINQ26"),
        ("a", " "),
    ];
    assert!(state.observe_market(Some(("a", "WINV26")), &listed));
    // Two providers of one symbol are two; a saved symbol keeps no provider.
    assert_eq!(
        offered(&state),
        [
            ("a", "WINV26"),
            ("a", "WINQ26"),
            ("b", "WINQ26"),
            ("", "WINJ26")
        ]
    );
    let allocation = state.offered_markets[0].1.as_ptr();
    assert!(!state.observe_market(Some(("a", "WINV26")), &listed));
    assert_eq!(
        state.offered_markets[0].1.as_ptr(),
        allocation,
        "an unchanged paint retains the cached strings"
    );
    assert!(state.observe_market(Some(("b", "WINJ26")), &[("a", "WINV26")]));
    assert_eq!(offered(&state), [("b", "WINJ26"), ("a", "WINV26")]);
    // A replayed symbol on a feed that does not list it gets no second chip.
    assert!(state.observe_market(Some(("b", "WINV26")), &[("a", "WINV26")]));
    assert_eq!(state.chart_market(), Some(("a", "WINV26")));
    assert_eq!(offered(&state), [("a", "WINV26"), ("", "WINJ26")]);
}

fn offered(state: &State) -> Vec<(&str, &str)> {
    let markets = state.offered_markets.iter();
    markets
        .map(|(provider, symbol)| (&**provider, &**symbol))
        .collect()
}

// These semantic tests moved from app::replay_view. Their scan receipts are
// supplied values; actual folder and CSV behavior remains covered in app.
fn initialized(stored: Option<&str>, day_before: Option<bool>) -> State {
    let mut state = State::default();
    Model::update(
        &mut state,
        Intent::Initialize {
            folder: stored.unwrap_or_default().to_owned(),
            stored: stored.map(str::to_owned),
            day_before,
        },
    );
    state
}
/// Settles the scan `intent` asks for; answers the folder it asked to remember.
fn settle_scan(state: &mut State, intent: Intent) -> Option<Option<String>> {
    let effect = Model::update(state, intent);
    let Some(LocalEffect::Scan { folder }) = effect.local else {
        panic!("the fixture must request a scan");
    };
    Model::update(
        state,
        Intent::ScanCompleted(Library {
            root: PathBuf::from(folder),
            ..library(&[])
        }),
    );
    effect.folder_change
}
#[test]
fn a_fresh_view_is_closed_paused_and_starts_at_one_times() {
    let view = initialized(None, None);
    assert!(!view.browser_open);
    assert_eq!(view.speed, 1.0);
    assert!(
        !view.autoplay,
        "a replay opens on its first print and waits for the trader"
    );
    assert!(view.day_before, "yesterday comes unless it was turned off");
    assert_eq!(
        view.day_before_stored, None,
        "and a default nobody chose is not a choice to write down"
    );
    assert!(view.library.is_none());
    assert!(view.loading.is_none(), "nothing is being parsed yet");
}

#[test]
fn a_tick_is_written_down_once_and_a_staged_hook_never_is() {
    let mut view = initialized(Some("D:/tape"), Some(true));
    assert!(view.day_before);
    for (wanted, written, why) in [
        (true, None, "nothing has changed"),
        (false, Some(false), "the tick is written"),
        (false, None, "one choice is written once"),
    ] {
        let effects = Model::update(&mut view, Intent::SetDayBefore(wanted));
        assert_eq!(effects.day_before_change, written, "{why}");
        assert_eq!(view.day_before, wanted, "{why}");
    }
    assert_eq!(view.day_before_stored, Some(false));

    // A validation run wears the setting for that run and leaves the
    // trader's own cockpit exactly as it found it.
    assert_eq!(
        Model::update(&mut view, Intent::StageDayBefore(true)),
        Effects::default()
    );
    assert!(view.day_before, "the run sees what the hook asked for");
    assert_eq!(
        view.day_before_stored,
        Some(false),
        "and the file still holds the trader's answer"
    );
}

/// The report this whole change answers: the trader points the browser at
/// their recordings, and the app has something to write down instead of
/// starting the next launch on nowhere.
#[test]
fn a_folder_the_trader_chose_is_offered_for_remembering_once() {
    let mut view = initialized(None, None);
    view.folder = "D:/tape".to_string();
    assert_eq!(
        settle_scan(&mut view, Intent::ChooseFolder),
        Some(Some("D:/tape".to_owned())),
        "the pick is written on the frame it was made"
    );
    assert_eq!(view.stored.as_deref(), Some("D:/tape"));
}

/// Scanning is not choosing. Opening the browser and the autostart hook
/// both scan, and neither is the trader pointing anywhere — a scan that
/// stored its folder would freeze the default, or a QA run's scratch
/// folder, into the workspace.
#[test]
fn a_scan_the_app_started_stores_nothing() {
    let mut view = initialized(None, None);
    assert_eq!(settle_scan(&mut view, Intent::Rescan), None);
    assert_eq!(view.stored.as_deref(), None, "still never chosen");
}

/// Typing is not choosing either. A half-typed path must never reach the
/// file and replace the folder that was working.
#[test]
fn typing_in_the_field_alone_changes_nothing() {
    let mut view = initialized(Some("D:/tape"), None);
    assert_eq!(
        Model::update(&mut view, Intent::SetFolderDraft("D:/ta".into())),
        Effects::default()
    );
    assert_eq!(view.stored.as_deref(), Some("D:/tape"));
}

/// Emptying the field is un-choosing, not choosing "" — the empty string
/// is what used to resolve to the process's working directory.
#[test]
fn an_emptied_field_forgets_the_pick_rather_than_storing_nothing() {
    let mut view = initialized(Some("D:/tape"), None);
    view.folder = String::new();
    assert_eq!(settle_scan(&mut view, Intent::ChooseFolder), Some(None));
    assert_eq!(view.stored.as_deref(), None);
}

/// The chart's own contract comes first, the catalogue next, and what is
/// already on disk after that — each named once.
#[test]
fn the_offered_contracts_lead_with_the_chart_and_never_repeat() {
    let mut view = initialized(None, None);
    Model::update(&mut view, Intent::ScanCompleted(library(&[])));
    let catalogue = [("a", "WINQ26"), ("a", "WINV26")];
    view.observe_market(Some(("a", "WINV26")), &catalogue);
    assert_eq!(offered(&view), [("a", "WINV26"), ("a", "WINQ26")]);
}

/// A downloaded day takes the tab only while the tab still stands as Play
/// left it, both when it lands and when its file is handed over.
#[test]
fn a_landed_day_plays_only_where_play_was_pressed() {
    type Change = (
        u64,
        &'static str,
        Option<&'static str>,
        Option<&'static str>,
    );
    const SAME: Change = (1, "WINJ26", None, None);
    let rows: [(Change, Option<&str>); 6] = [
        (SAME, None),
        ((2, "WINJ26", None, None), Some("you changed tabs")),
        (
            (1, "WDOJ26", None, None),
            Some("the chart's source changed"),
        ),
        (
            (1, "WINJ26", Some("other.csv"), None),
            Some("the chart's source changed"),
        ),
        (
            (1, "WINJ26", None, Some("a position or order is open")),
            Some("a position or order is open"),
        ),
        (
            (1, "WINJ26", None, Some("a strategy is armed")),
            Some("a strategy is armed"),
        ),
    ];
    let observe = |state: &mut State, (tab, symbol, replay, held): Change| {
        state.observe_stand(tab, ("mt5", symbol), replay.map(Path::new), held);
    };
    let path = PathBuf::from("recordings/WINJ26/2026-03-16.csv");
    for (change, why) in rows {
        for before_landing in [true, false] {
            let mut state = State::default();
            observe(&mut state, SAME);
            Model::update(&mut state, Intent::WantPlay(false));
            if before_landing {
                observe(&mut state, change);
            }
            let landed = Model::update(&mut state, Intent::Landed(path.clone()));
            let loads = !before_landing || why.is_none();
            assert_eq!(landed.local.is_some(), loads, "{change:?}");
            observe(&mut state, change);
            let opened = loads && {
                let done = Model::update(&mut state, Intent::LoadCompleted(Ok(())));
                done.open_loaded.is_some()
            };
            assert_eq!(opened, why.is_none(), "{change:?} {before_landing}");
            let line = why.map(|why| format!("Saved, not played: {why}."));
            assert_eq!(state.error, line, "{change:?} {before_landing}");
        }
    }
}

/// A folder of `(source, symbol, day)`; `""` is a file that names no source.
fn folder(files: &[(&str, &str, &str)]) -> Library {
    let mut held = library(&["20260313"]);
    let one = held.sessions.remove(0);
    held.sessions = files
        .iter()
        .enumerate()
        .map(|(at, (source, symbol, day))| {
            let mut entry = one.clone();
            entry.path = PathBuf::from(format!("{at}.csv"));
            entry.provider = (!source.is_empty()).then(|| (*source).to_owned());
            (entry.symbol, entry.date) = ((*symbol).to_owned(), SessionDate::parse(day));
            entry
        })
        .collect();
    held
}

#[test]
fn saved_days_are_one_row_per_source_symbol_and_day_newest_first() {
    let mut files = folder(&[
        ("mt", "WINV26", "20261230"),
        ("mt", "WINV26", "20261230"),
        ("", "WINV26", "20261230"),
        ("", "WINJ26", "20260313"),
        ("gone", "BTCUSDT", "20261231"),
        ("mt", "WINV26", "undated"),
    ]);
    files.sessions[4].holed = true;
    let rows: Vec<String> = saved_days(&files)
        .iter()
        .map(|row| format!("{} {}", row.path.display(), row.line(&row.provider)))
        .collect();
    assert_eq!(
        rows,
        [
            "4.csv BTCUSDT · gone · 2026-12-31 · 50 B · with holes",
            // The second file and the one with no source are not repeated.
            "0.csv WINV26 · mt · 2026-12-30 · 50 B",
            "3.csv WINJ26 · no source · 2026-03-13 · 50 B",
        ]
    );
    // A recording beside a download is named, and never offered again.
    let mut rows = saved_days(&files);
    rows[1].recorded = true;
    let card = picked_tape(&rows, &rows[1].path, "50 B");
    assert_eq!(card.line, "Recorded, 50 B. Opens at once.");
    assert!(!card.again);
}

#[test]
fn a_paused_choice_governs_the_hands_play_and_never_a_calls() {
    let mut state = State {
        folder: "replay".into(),
        ..State::default()
    };
    Model::update(&mut state, Intent::ScanCompleted(library(&["20260313"])));
    let path = state.library.as_ref().unwrap().sessions[0].path.clone();
    Model::update(&mut state, Intent::SetOpensPaused(true));
    Model::update(&mut state, Intent::Play(path.clone()));
    assert!(!state.autoplay, "the page's Play opens paused");
    for paused in [false, true] {
        Model::update(&mut state, Intent::WantPlay(paused));
        Model::update(&mut state, Intent::Landed(path.clone()));
        assert_eq!(state.autoplay, !paused, "the press carries its choice");
    }
}

#[test]
fn the_market_field_offers_each_market_with_its_source_and_keeps_saved_days() {
    let mut state = State::default();
    let files = folder(&[("gone", "BTCUSDT", "20261231"), ("", "WINJ26", "20260313")]);
    Model::update(&mut state, Intent::ScanCompleted(files));
    // The chart's source downloads nothing and holds nothing: not offered.
    state.observe_market(Some(("sim", "DEMO")), &[("bin", "BTCUSDT")]);
    let venue = |id: &str| Venue {
        feed_id: id.to_owned(),
        name: id.to_owned(),
        chip: 'B',
        kind: VenueKind::Live,
        bar: None,
        bridged: false,
        missing: None,
    };
    let sources = MarketSnapshot {
        venues: vec![venue("bin"), venue("mt")],
        ..MarketSnapshot::default()
    };
    for (row, query, expected) in [
        (
            "saved first, then the sources' own",
            "",
            &[
                "gone BTCUSDT 1 day saved",
                " WINJ26 1 day saved",
                "bin BTCUSDT nothing saved yet",
            ][..],
        ),
        (
            "every source of a typed market",
            "btc",
            &["gone BTCUSDT 1 day saved", "bin BTCUSDT nothing saved yet"][..],
        ),
        (
            "text no market matches is asked of each source that downloads",
            "SOL",
            &["bin SOL ask bin", "mt SOL ask mt"][..],
        ),
    ] {
        let taken = |_: &str, symbol: &str| Some(symbol.to_owned());
        let listing = market_list(&state, &sources, str::to_owned, query, |_| true, taken);
        let rows: Vec<String> = listing
            .rows()
            .map(|one| format!("{} {} {}", one.feed_id, one.symbol, one.status.label()))
            .collect();
        assert_eq!(rows, expected, "{row}");
    }
}

/// A source that cannot serve is listed with its reason and never chosen; its
/// saved days stay, and a status line stays under any match.
#[test]
fn the_market_field_names_why_a_source_cannot_serve() {
    use quantick_workspace::market_list::{
        MissingPlugin, PluginMissing, SearchAnswer, SearchState,
    };
    let mut state = State::default();
    let files = folder(&[("off", "WINJ26", "20260313")]);
    Model::update(&mut state, Intent::ScanCompleted(files));
    state.observe_market(None, &[("bin", "BTCUSDT"), ("web", "ETHUSDT")]);
    let venue = |id: &str, why: Option<PluginMissing>| Venue {
        feed_id: id.to_owned(),
        name: id.to_owned(),
        chip: 'B',
        kind: VenueKind::Live,
        bar: None,
        bridged: false,
        missing: why.map(|why| MissingPlugin {
            plugin: id.to_owned(),
            why,
        }),
    };
    let market = |feed: &str, symbol: &str| CatalogMarket {
        feed_id: feed.to_owned(),
        symbol: symbol.to_owned(),
        asset: symbol.to_owned(),
        aliases: Vec::new(),
        user_added: false,
    };
    let mut sources = MarketSnapshot {
        venues: vec![
            venue("bin", None),
            venue("off", Some(PluginMissing::Off)),
            venue("gone", Some(PluginMissing::NotInstalled)),
            venue("web", None),
        ],
        markets: vec![
            market("bin", "BTCUSDT"),
            market("off", "WINJ26"),
            market("off", "WINM26"),
            market("web", "ETHUSDT"),
        ],
        ..MarketSnapshot::default()
    };
    sources.extras.answers = vec![SearchAnswer {
        plugin: "Bridge".to_owned(),
        state: SearchState::NotRunning,
        markets: Vec::new(),
    }];
    let down = "Bridge is not running: the config's list only";
    for (case, query, expected) in [
        (
            "a saved day of a source that is off still plays",
            "winj",
            &["+off WINJ26 1 day saved", down][..],
        ),
        (
            "its other markets say why",
            "winm",
            &["-off WINM26 plugin off", down][..],
        ),
        (
            "a source with no days says so",
            "eth",
            &["-web ETHUSDT no days to download", down][..],
        ),
        (
            "text no source lists",
            "WING27",
            &[
                down,
                "No configured source lists this market.",
                "+bin WING27 ask bin",
                "-off WING27 plugin off",
                "-gone WING27 not installed",
                "-web WING27 no days to download",
            ][..],
        ),
    ] {
        let taken = |_: &str, symbol: &str| Some(symbol.to_owned());
        let served = |provider: &str| provider != "web";
        let listing = market_list(&state, &sources, str::to_owned, query, served, taken);
        let mut said = Vec::new();
        for group in &listing.groups {
            if group.rows.is_empty() || group.heading == NO_SOURCE_LISTS {
                said.push(group.heading.clone());
            }
            said.extend(group.rows.iter().map(|row| {
                let mark = if row.selectable() { '+' } else { '-' };
                let label = row.status.label();
                format!("{mark}{} {} {label}", row.feed_id, row.symbol)
            }));
        }
        assert_eq!(said, expected, "{case}");
    }
}

#[test]
fn the_page_asks_once_a_choice_and_never_again_by_itself_after_a_failure() {
    let mut auto = AutoLookUp::default();
    let facts = |symbol, asking, answered| LookUpFacts {
        provider: "bin",
        symbol,
        may_ask: true,
        asking,
        answered,
    };
    assert!(auto.step(facts("ONE", false, false)), "a chosen market");
    assert!(!auto.step(facts("ONE", true, false)), "while it is out");
    for _ in 0..3 {
        assert!(
            !auto.step(facts("ONE", false, false)),
            "failed or cancelled"
        );
    }
    assert!(auto.step(facts("TWO", false, false)), "another choice");
    // Left for a third market before any answer: no failure of the second.
    assert!(auto.step(facts("SIX", false, false)));
    assert!(auto.step(facts("TWO", false, false)));
    assert!(!auto.step(facts("ONE", false, false)), "still unanswered");
}

#[test]
fn an_enter_waits_for_the_search_and_asks_the_raw_text_only_when_it_found_nothing() {
    let mut held = HeldEnter::default();
    // (entered, query, a listed row is selected, searching) -> pick now
    assert!(!held.step(true, "avax", false, true), "still searching");
    assert!(!held.step(false, "avax", false, true));
    assert!(held.step(false, "avax", true, false), "the answer landed");
    assert!(!held.step(false, "avax", true, false), "taken once");
    assert!(!held.step(true, "zzzq", false, true));
    assert!(
        held.step(false, "zzzq", false, false),
        "nothing: the ask row"
    );
    assert!(held.step(true, "win", true, true), "already listed");
    assert!(!held.step(true, "so", false, true));
    assert!(!held.step(false, "sol", true, false), "the text changed");
    assert!(!held.step(true, "avax", false, true));
    held.clear();
    assert!(!held.step(false, "avax", true, false), "the field was left");
}
