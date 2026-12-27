use super::*;

/// Every QA hook and autostart run leans on this: an explicit ask wins,
/// so validation never reads or writes the trader's real cockpit.
///
/// The lookup is injected, so no test touches the process environment.
#[test]
fn an_explicit_environment_ask_beats_the_home() {
    let asked = capture_override("ui-state.toml", |env| {
        (env == "QUANTICK_UI_STATE").then(|| "D:/somewhere/else.toml".into())
    });
    assert_eq!(asked, Some("D:/somewhere/else.toml".into()));
    assert_eq!(capture_override("unknown.toml", |_| Some("x".into())), None);
    let catalog = capture_override(quantick_paper::state::INSTRUMENTS_FILE, |env| {
        (env == "QUANTICK_INSTRUMENTS").then(|| "D:/scratch/instruments.toml".into())
    });
    assert_eq!(
        catalog,
        Some("D:/scratch/instruments.toml".into()),
        "a harness run reads its own instrument catalog, never the trader's"
    );
}

/// Two stores may never share a file or a key: the bundle keys sections
/// by one and the rescue copies by the other.
#[test]
fn every_store_is_named_once() {
    let stores = cockpit_stores(|_| PathBuf::new());
    let mut keys: Vec<_> = stores.iter().map(|store| store.key).collect();
    let mut files: Vec<_> = stores.iter().map(|store| store.file).collect();
    let (before_keys, before_files) = (keys.len(), files.len());
    keys.sort_unstable();
    keys.dedup();
    files.sort_unstable();
    files.dedup();
    assert_eq!(keys.len(), before_keys, "two stores share a bundle key");
    assert_eq!(files.len(), before_files, "two stores share a file name");
}

#[test]
fn resolve_override_skips_the_platform_and_failed_shelf_uses_the_launch_path() {
    let home = StoreHome::new();
    assert_eq!(
        home.resolve(
            "ui-state.toml",
            || panic!("explicit path needs no shelf"),
            |_| Some("capture.toml".into())
        ),
        PathBuf::from("capture.toml")
    );
    let dir = crate::scratch::ScratchDir::new("unavailable-shelf");
    let file = dir.path().join("regular-file");
    std::fs::write(&file, "leave this file alone").unwrap();
    assert_eq!(
        home.resolve("layouts.toml", || Some(file.clone()), |_| None),
        PathBuf::from("layouts.toml")
    );
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "leave this file alone"
    );
    assert_eq!(home.home(|| panic!("shelf failure is cached")), None);
}

/// A run whose home cannot be used says why and where its files go; a run
/// with a home, or one that never asked for it, says nothing.
#[test]
fn a_home_that_cannot_be_used_is_told_with_the_folder_used_instead() {
    let dir = crate::scratch::ScratchDir::new("home-fallback-notice");
    let blocked = dir.path().join("regular-file");
    std::fs::write(&blocked, "in the way").unwrap();
    let launch = Path::new("the-launch-folder");
    for (row, shelf, why) in [
        ("no Documents", None, Some("No Documents folder was found")),
        (
            "blocked",
            Some(blocked.clone()),
            Some(blocked.to_str().unwrap()),
        ),
        ("healthy", Some(dir.path().join("Quantick")), None),
    ] {
        let home = StoreHome::new();
        assert_eq!(home.fallback_notice(launch), None, "{row}: not asked yet");
        let found = home.home(|| shelf);
        assert_eq!(found.is_none(), why.is_some(), "{row}");
        let notice = home.fallback_notice(launch);
        assert_eq!(notice.is_some(), why.is_some(), "{row}: {notice:?}");
        if let (Some(notice), Some(why)) = (notice, why) {
            assert!(notice.contains(why), "{row}: {notice}");
            assert!(
                notice.contains("go to the-launch-folder"),
                "{row}: {notice}"
            );
        }
    }
}

/// Every store row's path for this run, against the per-store answers the
/// app's sixteen shims gave before one resolver replaced them. A drift here
/// is a trader's cockpit opening empty.
#[test]
fn every_store_resolves_where_its_shim_did() {
    use quantick_stores::{alerts, appearance, layouts, market_settings, symbols_file, workspaces};
    // The layouts file is captured elsewhere, as a harness run points it.
    let base = |file: &str| match file {
        layouts::LAYOUTS_FILE => PathBuf::from("D:/run/layouts.toml"),
        _ => PathBuf::from("home").join(file),
    };
    let none = |_: &str| None;
    let harness = |env: &str| (env == "QUANTICK_LAYOUTS").then(|| "D:/run/layouts.toml".into());
    let both = |env: &str| match env {
        "QUANTICK_LAYOUTS" => Some("D:/run/layouts.toml".into()),
        "QUANTICK_MARKET_SETTINGS" => Some("D:/own/market.toml".into()),
        _ => None,
    };
    type Lookup<'a> = &'a dyn Fn(&str) -> Option<std::ffi::OsString>;
    let rows: [(&str, &str, Lookup, Option<PathBuf>, PathBuf); 7] = [
        (
            "plain store",
            symbols_file::SYMBOLS_FILE,
            &both,
            None,
            base(symbols_file::SYMBOLS_FILE),
        ),
        (
            "workspaces beside layouts",
            workspaces::WORKSPACES_FILE,
            &none,
            None,
            PathBuf::from("D:/run").join(workspaces::WORKSPACES_FILE),
        ),
        (
            "market beside a captured layouts",
            market_settings::MARKET_SETTINGS_FILE,
            &harness,
            None,
            PathBuf::from("D:/run").join(market_settings::MARKET_SETTINGS_FILE),
        ),
        (
            "market's own capture wins",
            market_settings::MARKET_SETTINGS_FILE,
            &both,
            None,
            base(market_settings::MARKET_SETTINGS_FILE),
        ),
        (
            "alerts beside a captured layouts",
            alerts::ALERTS_FILE,
            &both,
            None,
            PathBuf::from("D:/run").join(alerts::ALERTS_FILE),
        ),
        (
            "operator theme wins",
            appearance::THEME_FILE,
            &none,
            Some("D:/theme.toml".into()),
            PathBuf::from("D:/theme.toml"),
        ),
        (
            "theme without operator path",
            appearance::THEME_FILE,
            &none,
            None,
            base(appearance::THEME_FILE),
        ),
    ];
    for (row, file, lookup, theme, expected) in rows {
        assert_eq!(store_path(file, &base, lookup, theme), expected, "{row}");
    }
}
