use super::*;

#[test]
fn an_output_name_carries_the_instrument_exactly_once() {
    // Both layouts exist in a real folder: `WINQ26/2026-08-11.csv` from
    // the exporter, and `WINQ26/WINQ26-2026-08-11.csv` from an older
    // one. They must produce the same readable name, which is also why
    // the collision suffix in `write_trades` exists.
    assert_eq!(
        output_stem("WINQ26", Path::new("C:/data/WINQ26/2026-08-11.csv")),
        "WINQ26-2026-08-11"
    );
    assert_eq!(
        output_stem("WINQ26", Path::new("C:/data/WINQ26/WINQ26-2026-08-11.csv")),
        "WINQ26-2026-08-11"
    );
    // `WDO$` is a real B3 symbol; the `$` must not reach the file name.
    assert_eq!(
        output_stem("WDO$", Path::new("C:/data/WDO$/2026-08-11.csv")),
        "WDO-2026-08-11"
    );
    // Degenerate names stay ugly but never come out empty, which is the
    // only property that matters: an empty stem would write over the
    // folder's own `.csv`.
    assert!(!output_stem("WINQ26", Path::new("C:/data/x/.csv")).is_empty());
    assert!(!output_stem("", Path::new("C:/data/x/2026-08-11.csv")).is_empty());
    assert_eq!(output_stem("WINQ26", Path::new("")), "WINQ26");
}

#[test]
fn a_day_window_parses_and_rejects() {
    assert_eq!(Day::parse("2026-08-11"), Some(Day(2026, 8, 11)));
    assert!(Day::parse("2026-13-01").is_none(), "no month 13");
    assert!(Day::parse("2026-08").is_none(), "a day is required");
    assert!(Day::parse("2026-08-11-01").is_none(), "no fourth field");
    assert!(Day::parse("").is_none());
    assert!(Day(2026, 8, 10) < Day(2026, 8, 11), "days order");
    assert!(Day(2025, 12, 31) < Day(2026, 1, 1), "across a year");
}

#[test]
fn a_rate_over_no_elapsed_time_is_zero_not_a_division_by_zero() {
    assert_eq!(rate(1_000, std::time::Duration::ZERO), 0);
    assert_eq!(rate(1_000, std::time::Duration::from_secs(1)), 1_000);
    assert_eq!(rate(500, std::time::Duration::from_millis(250)), 2_000);
}

#[test]
fn strategy_selection_refuses_contradictions_instead_of_picking_one() {
    assert_eq!(
        resolve_strategy(None, false, false),
        Ok(StrategyKind::EmaCross)
    );
    assert_eq!(
        resolve_strategy(None, true, false),
        Ok(StrategyKind::Script),
        "a bare --script means the script strategy"
    );
    assert_eq!(
        resolve_strategy(None, false, true),
        Ok(StrategyKind::ForceRegion),
        "a bare --region means the force-region strategy"
    );
    assert_eq!(
        resolve_strategy(Some(StrategyKind::Script), true, false),
        Ok(StrategyKind::Script)
    );
    // Every one of these would otherwise run a rule the operator did not
    // ask for, and the report would look perfectly ordinary doing it.
    assert!(resolve_strategy(Some(StrategyKind::Script), false, false).is_err());
    assert!(resolve_strategy(Some(StrategyKind::EmaCross), true, false).is_err());
    assert!(resolve_strategy(Some(StrategyKind::ForceRegion), false, false).is_err());
    assert!(resolve_strategy(None, true, true).is_err());
    assert!(resolve_strategy(Some(StrategyKind::EmaCross), false, true).is_err());
    assert!(resolve_strategy(Some(StrategyKind::Script), true, true).is_err());
    assert!(resolve_strategy(Some(StrategyKind::ForceRegion), true, true).is_err());
}

#[test]
fn a_region_spec_parses_or_refuses_whole() {
    let spec = RegionSpec::parse("108000:109000:sell").expect("well-formed");
    assert_eq!(spec.side, Side::Sell);
    assert_eq!(spec.low, Decimal::from(108_000));
    assert_eq!(spec.high, Decimal::from(109_000));
    for broken in [
        "108000:109000",
        "108000:109000:short",
        "a:b:buy",
        "108000:109000:buy:extra",
        "-1:2:buy",
    ] {
        assert!(RegionSpec::parse(broken).is_err(), "{broken}");
    }
}

#[test]
fn every_registered_strategy_name_parses() {
    // The usage text and the parser read the same table; a row added to
    // one and not the other would advertise a name that does not work.
    for (name, _) in STRATEGIES {
        assert!(
            StrategyKind::parse(name).is_some(),
            "`{name}` is advertised in --help but not accepted"
        );
    }
    assert!(StrategyKind::parse("nope").is_none());
    assert!(usage().contains(STRATEGIES[0].0));
    assert!(usage().contains(STRATEGIES[1].0));
}

#[test]
fn two_sessions_that_name_alike_do_not_overwrite_each_other() {
    // A real folder holds the same day twice, once as `2026-08-11.csv`
    // and once as `WINQ26-2026-08-11.csv`. Both reduce to one output
    // name, and losing a whole day's trades to a silent overwrite would
    // leave a folder that looks complete.
    let folder = Path::new("out");
    let mut taken = BTreeSet::new();
    let first = reserve_path(folder, "WINQ26-2026-08-11", &mut taken);
    let second = reserve_path(folder, "WINQ26-2026-08-11", &mut taken);
    let third = reserve_path(folder, "WINQ26-2026-08-11", &mut taken);
    assert_eq!(first, folder.join("WINQ26-2026-08-11.csv"));
    assert_eq!(second, folder.join("WINQ26-2026-08-11-2.csv"));
    assert_eq!(third, folder.join("WINQ26-2026-08-11-3.csv"));
    assert_eq!(taken.len(), 3, "every name was kept");

    let other = reserve_path(folder, "WINQ26-2026-08-12", &mut taken);
    assert_eq!(
        other,
        folder.join("WINQ26-2026-08-12.csv"),
        "an unrelated session keeps its plain name"
    );
}
