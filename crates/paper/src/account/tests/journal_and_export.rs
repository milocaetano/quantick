use super::*;

/// A round trip driven entirely through the account, and journaled.
///
/// The ticket is not constructed anywhere in this test. That is the whole
/// claim of the extraction: the money path runs without one.
#[test]
fn the_account_trades_and_journals_without_a_ticket() {
    let dir = ScratchDir::new("account-round-trip");
    let mut account = account(&dir, "ACCTX");

    account.seed(&print(0, 100));
    account.market(Side::Buy, Decimal::from(100), Bracket::none(), &plain_env());
    account.on_trade(&print(1, 100));
    let events = account.dispatch(Command::ClosePosition);
    account.handle_events(events);
    account.on_trade(&print(2, 105));

    assert!(account.is_flat(), "the position closed");
    assert_eq!(account.session_trades().len(), 1, "one round trip");
    assert_eq!(
        account.session_trades()[0].pnl_points,
        Decimal::from(5),
        "100 to 105 is five points"
    );

    let folder = dir.path().join("ACCTX");
    let files: Vec<_> = std::fs::read_dir(&folder)
        .expect("the symbol folder exists")
        .flatten()
        .collect();
    assert_eq!(files.len(), 1, "one session, one file");
    let text = std::fs::read_to_string(files[0].path()).expect("readable");
    assert!(
        text.contains("# symbol=ACCTX"),
        "the journal names the instrument: {text}"
    );
}

/// Costs the host declares price the account's simulator fills, and the
/// journal keeps the fees beside the gross points.
#[test]
fn declared_fill_costs_reach_the_simulator_and_the_journal() {
    let dir = ScratchDir::new("account-fill-costs");
    let mut account = account(&dir, "ACCTX");
    let costs = quantick_trading::FillCosts::new(
        quantick_trading::Commission::PerContract(Decimal::ONE),
        1,
        Some(Decimal::ONE),
        false,
    )
    .expect("valid costs");
    account.set_fill_costs(costs);

    account.seed(&print(0, 100));
    account.market(Side::Buy, Decimal::from(100), Bracket::none(), &plain_env());
    account.on_trade(&print(1, 100));
    let events = account.dispatch(Command::ClosePosition);
    account.handle_events(events);
    account.on_trade(&print(2, 105));

    let trade = &account.session_trades()[0];
    assert_eq!(
        (trade.entry_price, trade.exit_price),
        (Decimal::from(101), Decimal::from(104))
    );
    assert_eq!(
        trade.pnl_points,
        Decimal::from(3),
        "gross, after the slippage"
    );
    assert_eq!(trade.fees_points, Decimal::from(2), "one point a side");
    let folder = dir.path().join("ACCTX");
    let file = std::fs::read_dir(&folder)
        .expect("the symbol folder exists")
        .flatten()
        .next()
        .expect("one journal");
    let text = std::fs::read_to_string(file.path()).expect("readable");
    let reread = quantick_sim::history::parse(&text).expect("the journal parses");
    assert_eq!(reread.trades, account.session_trades().to_vec());
}

/// One fixed tape, one journal, asserted byte for byte.
///
/// This is the money path's golden. It was written against `app`'s
/// ticket *before* the policy half moved into an account of its own, and
/// its expected bytes did not change when that account moved into this
/// crate — that is the whole point. An extraction that alters a fill
/// rule, a bracket price, the risk lock's arithmetic, a rounding or the
/// journal's own format fails here rather than in front of the trader,
/// and it fails naming the byte.
///
/// The tape is fixed in every respect the writer reads: prices and
/// quantities are exact decimals, every timestamp is derived from the
/// print's own `agg_id` rather than a clock, and the session file's name
/// comes from the first close's `closed_ms`. So the file name is
/// asserted too — a session that opened a differently named file would
/// still hold the right rows, and the trader would still have lost the
/// trade in a folder nobody reads.
///
/// Four round trips, chosen to cover the four ways a position ends:
/// a long closed by hand, a short closed by hand, a long stopped out,
/// and a long taken at its target. The last two carry the ticket's two
/// offsets, so the bracket arithmetic is under the golden and not only
/// the flat manual close. In `app` those offsets were typed into the
/// ticket's boxes; here they arrive as the [`TicketForm`] the ticket
/// resolves its boxes into, which is the only part of it the account
/// ever read.
#[test]
fn the_journal_bytes_are_fixed() {
    // Its own scratch folder, carrying a run token and removed with the
    // value: a reused process id would otherwise hand this run the last
    // one's journal, and the golden would fail on a file it never wrote.
    let dir = ScratchDir::new("paper-journal-golden");
    let mut account = PaperAccount::with_trades_dir(dir.path().to_path_buf());
    account.set_symbol("GOLDEN");
    account.seed(&print(0, 100));
    let bare = plain_form();

    // 1. A long, entered at the market and closed by hand: +5.
    ticket_market(&mut account, Side::Buy, &bare);
    account.on_trade(&print(1, 100));
    let events = account.dispatch(Command::ClosePosition);
    account.handle_events(events);
    account.on_trade(&print(2, 105));

    // 2. A short, the same way: 105 down to 103 is +2.
    ticket_market(&mut account, Side::Sell, &bare);
    account.on_trade(&print(3, 105));
    let events = account.dispatch(Command::ClosePosition);
    account.handle_events(events);
    account.on_trade(&print(4, 103));

    // 3. A long with protection, stopped out: a stop offset of 2 and a
    //    profit offset of 6, exactly what the ticket's boxes held.
    let protected = TicketForm {
        quantity: Ok(Decimal::ONE),
        offsets: Some((Some(Decimal::from(2)), Some(Decimal::from(6)))),
    };
    ticket_market(&mut account, Side::Buy, &protected);
    account.on_trade(&print(5, 103));
    account.on_trade(&print(6, 101));

    // 4. A long with the same protection, taken at its target.
    ticket_market(&mut account, Side::Buy, &protected);
    account.on_trade(&print(7, 101));
    account.on_trade(&print(8, 107));

    let folder = dir.path().join("GOLDEN");
    let mut files: Vec<_> = std::fs::read_dir(&folder)
        .expect("the symbol folder exists")
        .flatten()
        .map(|entry| entry.path())
        .collect();
    files.sort();
    assert_eq!(files.len(), 1, "one session, one file: {files:?}");
    assert_eq!(
        files[0].file_name().and_then(|name| name.to_str()),
        Some(JOURNAL_GOLDEN_FILE),
        "the session file is named from the first close, not from a clock"
    );

    let text = std::fs::read_to_string(&files[0]).expect("readable");
    assert_eq!(
        text, JOURNAL_GOLDEN,
        "the journal's bytes moved; the money path is not what it was"
    );
}

#[test]
fn utc_compact_matches_known_timestamps() {
    // 2026-03-16 13:01:08 UTC.
    assert_eq!(utc_compact(1_773_666_068_000), "20260316-130108");
    // The epoch itself.
    assert_eq!(utc_compact(0), "19700101-000000");
}

#[test]
fn the_export_csv_carries_readable_stamps_and_running_equity() {
    let trade = |closed_ms: i64, pnl: i64, mae: Option<i64>| ClosedTrade {
        entry_agg_id: mae.map(|_| 1),
        exit_agg_id: mae.map(|_| 2),
        mae_points: mae.map(Decimal::from),
        mfe_points: mae.map(Decimal::from),
        origin: mae.map(|_| TradeOrigin::Agent("claude".to_owned())),
        ..ClosedTrade::new(
            Side::Buy,
            Decimal::ONE,
            Decimal::from(100),
            Decimal::from(100 + pnl),
            closed_ms - 60_000,
            closed_ms,
        )
    };
    let rows = vec![
        HistoryRow {
            symbol: "BTCUSDT".to_owned(),
            source: Some(history::SessionSource::Live),
            trade: trade(1_773_666_068_000, 5, Some(2)),
            session: None,
            trade_ref: history::TradeRef::default(),
            tags: Vec::new(),
        },
        HistoryRow {
            symbol: "WINQ26".to_owned(),
            source: None,
            trade: trade(1_773_666_368_000, -2, None),
            session: None,
            trade_ref: history::TradeRef::default(),
            tags: Vec::new(),
        },
    ];
    let declared = crate::risk_sizing::InstrumentBook::new();
    let catalog = crate::instruments::InstrumentCatalog::default();
    let text = export_csv(
        &rows,
        &crate::pnl::PnlBook {
            declared: &declared,
            catalog: &catalog,
            feed: "",
        },
    );
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 3, "header plus two rows");
    assert!(lines[0].starts_with("symbol,side,quantity,opened_ms,opened_utc"));
    assert!(
        lines[0].ends_with(",pnl_per_unit,pnl_money,currency,fees_points,net_points,origin"),
        "{}",
        lines[0]
    );
    assert!(
        lines[1].contains("2026-03-16T13:01:08Z"),
        "human-readable UTC beside the epoch: {}",
        lines[1]
    );
    assert!(
        lines[1].ends_with(",manual,1,2,2,2,live,5,,,0,5,agent:claude"),
        "{}",
        lines[1]
    );
    assert!(
        lines[2].contains(",3,"),
        "running equity 5 + (-2): {}",
        lines[2]
    );
    assert!(
        lines[2].ends_with(",manual,,,,,,-2,,,0,-2,"),
        "unknown v1 fields, an unrecorded source and origin stay empty: {}",
        lines[2]
    );
}

#[test]
fn the_journal_export_orders_rows_and_names_the_file_from_the_stamp() {
    let row = |closed_ms: i64| HistoryRow {
        symbol: "BTCUSDT".to_owned(),
        source: None,
        trade: ClosedTrade::new(
            Side::Buy,
            Decimal::ONE,
            Decimal::from(100),
            Decimal::from(101),
            closed_ms - 1_000,
            closed_ms,
        ),
        session: None,
        trade_ref: history::TradeRef::default(),
        tags: Vec::new(),
    };
    let declared = crate::risk_sizing::InstrumentBook::new();
    let catalog = crate::instruments::InstrumentCatalog::default();
    let book = crate::pnl::PnlBook {
        declared: &declared,
        catalog: &catalog,
        feed: "",
    };
    let late_first = vec![row(2_000), row(1_000)];
    let export = journal_export(late_first.clone(), &book, 1_773_666_068_000).expect("rows");
    assert_eq!(export.file_name, "export-20260316-130108.csv");
    assert_eq!(export.count, 2);
    let sorted = vec![row(1_000), row(2_000)];
    assert_eq!(export.text, export_csv(&sorted, &book));
    assert_ne!(export.text, export_csv(&late_first, &book));
    assert_eq!(journal_export(Vec::new(), &book, 0), None);
}

/// The export carries what the report shows: the move per contract and the
/// money it made, in the instrument's own currency - empty where no point
/// value is known, never a guessed zero.
#[test]
fn the_export_csv_adds_per_contract_points_and_money() {
    let trade = |pnl: i64, quantity: i64| ClosedTrade {
        pnl_points: Decimal::from(pnl),
        ..ClosedTrade::new(
            Side::Buy,
            Decimal::from(quantity),
            Decimal::from(100),
            Decimal::from(100 + pnl / quantity),
            1_773_666_000_000,
            1_773_666_060_000,
        )
    };
    let row = |symbol: &str, trade: ClosedTrade| HistoryRow {
        symbol: symbol.to_owned(),
        source: None,
        trade,
        session: None,
        trade_ref: history::TradeRef::default(),
        tags: Vec::new(),
    };
    let rows = vec![row("WINV26", trade(400, 2)), row("XAUUSD", trade(30, 3))];
    let catalog = crate::instruments::InstrumentCatalog::parse(
        "version = 1
[instruments.\"WIN*\"]
currency = \"BRL\"
point_value = \"0.20\"
size_step = \"1\"
",
    )
    .expect("catalog");
    let declared = crate::risk_sizing::InstrumentBook::new();
    let text = export_csv(
        &rows,
        &crate::pnl::PnlBook {
            declared: &declared,
            catalog: &catalog,
            feed: "",
        },
    );
    let lines: Vec<&str> = text.lines().collect();
    assert!(
        lines[1].ends_with(",400,400,60000,manual,,,,,,200,80,BRL,0,400,"),
        "{}",
        lines[1]
    );
    assert!(
        lines[2].ends_with(",10,,,0,30,"),
        "unknown money stays empty: {}",
        lines[2]
    );
}

#[test]
fn long_export_paths_elide_to_the_file_name() {
    let short = std::path::Path::new("paper-trades/export-1.csv");
    assert_eq!(elide_path(short), short.display().to_string());
    let long = std::path::Path::new(
        "C:/some/extremely/long/path/that/never/ends/and/keeps/going/paper-trades/export-20260805-141233.csv",
    );
    let elided = elide_path(long);
    assert!(elided.starts_with('…'), "{elided}");
    assert!(elided.ends_with("export-20260805-141233.csv"), "{elided}");
}

#[test]
fn export_rows_remember_the_source_each_trade_closed_under() {
    let dir = ScratchDir::new("account-export-source");
    let mut account = account(&dir, "SRCX");
    account.seed(&print(0, 100));
    ticket_market(&mut account, Side::Buy, &plain_form());
    account.on_trade(&print(1, 100));
    let events = account.dispatch(Command::ClosePosition);
    account.handle_events(events);
    account.on_trade(&print(2, 105));
    account.set_session_source(history::SessionSource::Replay);
    let sources: Vec<_> = account
        .session_history_rows()
        .into_iter()
        .map(|row| row.source)
        .collect();
    assert_eq!(
        sources,
        vec![Some(history::SessionSource::Live)],
        "a trade keeps the source it closed under, not the current one"
    );
}

/// A journaled close raises the flag the host re-reads its report on, once:
/// the host takes it, and a print that closes nothing does not raise it
/// again.
#[test]
fn a_journaled_close_tells_the_host_once() {
    let dir = ScratchDir::new("account-journal-flag");
    let mut account = account(&dir, "FLAG");
    account.seed(&print(0, 100));
    ticket_market(&mut account, Side::Buy, &plain_form());
    account.on_trade(&print(1, 100));
    assert!(!account.take_journal_changed(), "an entry journals nothing");
    let events = account.dispatch(Command::ClosePosition);
    account.handle_events(events);
    account.on_trade(&print(2, 101));
    assert!(
        account.take_journal_changed(),
        "the close reached the journal"
    );
    assert!(!account.take_journal_changed(), "and the flag was taken");
    account.on_trade(&print(3, 102));
    assert!(
        !account.take_journal_changed(),
        "a quiet print raises nothing"
    );
}

/// A timeline reset flattens at the last mark, journals the forced close,
/// ends the session file and says what it swept.
#[test]
fn a_timeline_reset_journals_the_forced_close_and_ends_the_file() {
    let dir = ScratchDir::new("account-reset");
    let mut account = account(&dir, "RESET");
    account.seed(&print(0, 100));
    ticket_market(&mut account, Side::Buy, &plain_form());
    account.on_trade(&print(1, 100));
    account.on_trade(&print(2, 103));
    assert!(account.journal_path().is_none(), "nothing closed yet");

    let reset = account.reset_timeline();

    assert_eq!(
        reset,
        TimelineReset {
            had_position: true,
            had_orders: false,
            all_saved: true,
        }
    );
    assert!(account.is_flat(), "the position flattened");
    assert_eq!(account.session_trades().len(), 1, "at the last mark");
    assert!(
        account.take_journal_changed(),
        "a reset close invalidates the disk report just like another Closed event"
    );
    assert!(
        !account.take_journal_changed(),
        "the reset hint is consumed once"
    );
    assert!(
        account.journal_path().is_none(),
        "the reset ended the session file, so the next close opens a new one"
    );
    assert_eq!(
        account.session_journal_paths().len(),
        1,
        "the close was journaled"
    );
}

#[test]
fn reset_without_a_closed_event_does_not_create_or_erase_a_journal_hint() {
    let dir = ScratchDir::new("reset-no-close-hint");
    let mut account = account(&dir, "RESET");
    account.seed(&print(0, 100));
    let empty = account.reset_timeline();
    assert!(!empty.had_position && !empty.had_orders && empty.all_saved);
    assert!(!account.take_journal_changed());
    account.seed(&print(0, 100));
    ticket_market(&mut account, Side::Buy, &plain_form());
    let orders = account.reset_timeline();
    assert!(!orders.had_position && orders.had_orders && orders.all_saved);
    assert!(!account.take_journal_changed());
    account.seed(&print(0, 100));
    ticket_market(&mut account, Side::Buy, &plain_form());
    account.on_trade(&print(1, 100));
    let events = account.dispatch(Command::ClosePosition);
    account.handle_events(events);
    account.on_trade(&print(2, 105));
    let no_close = account.reset_timeline();
    assert!(!no_close.had_position && no_close.all_saved);
    assert!(
        account.take_journal_changed(),
        "the earlier close remains pending"
    );
    assert!(!account.take_journal_changed());
}

#[test]
fn a_failed_reset_journal_invalidates_but_never_claims_a_saved_row() {
    let dir = ScratchDir::new("reset-failed-journal");
    let mut account = account(&dir, "RESET");
    // A file where the per-symbol directory must go fails before any append.
    std::fs::write(dir.path().join("RESET"), b"not a directory").unwrap();
    account.seed(&print(0, 100));
    ticket_market(&mut account, Side::Buy, &plain_form());
    account.on_trade(&print(1, 100));
    account.on_trade(&print(2, 105));
    let reset = account.reset_timeline();
    assert!(reset.had_position && !reset.all_saved);
    assert!(account.is_flat());
    assert_eq!(account.session_trades().len(), 1, "the venue really closed");
    assert!(
        crate::report::load_history(dir.path(), Some("RESET"), &[])
            .rows
            .is_empty()
    );
    assert!(
        account.take_journal_changed(),
        "attempted close invalidates uncertain disk state"
    );
    assert!(!account.take_journal_changed());
    assert!(account.peek_toast().unwrap().contains("could not save"));
    assert!(account.journal_path().is_none());
}

#[test]
fn an_unnamed_reset_close_invalidates_without_inventing_persistence_or_io_warning() {
    let dir = ScratchDir::new("reset-unnamed");
    let mut account = PaperAccount::with_trades_dir(dir.path().to_path_buf());
    account.seed(&print(0, 100));
    ticket_market(&mut account, Side::Buy, &plain_form());
    account.on_trade(&print(1, 100));
    account.take_toast();
    let reset = account.reset_timeline();
    assert!(reset.had_position && !reset.all_saved);
    assert!(account.take_journal_changed());
    assert!(!account.take_journal_changed());
    assert!(
        account.peek_toast().is_none(),
        "missing symbol is not an IO warning"
    );
    assert!(
        crate::report::load_history(dir.path(), None, &[])
            .rows
            .is_empty()
    );
}

/// The same tape traded three times — each run ended by the timeline reset a
/// replay restart sends — lands in three session files, never one: the venue
/// stamp repeats, so the second and third runs take `.rerun-N` names.
#[test]
fn three_runs_of_one_tape_are_three_session_files() {
    let dir = ScratchDir::new("account-three-runs");
    let mut account = account(&dir, "RERUN");
    account.set_session_source(history::SessionSource::Replay);
    for _ in 0..3 {
        account.seed(&print(0, 100));
        ticket_market(&mut account, Side::Buy, &plain_form());
        account.on_trade(&print(1, 100));
        account.on_trade(&print(2, 103));
        account.reset_timeline();
    }
    let paths = account.session_journal_paths().to_vec();
    assert_eq!(paths.len(), 3, "{paths:?}");
    let names: Vec<String> = paths
        .iter()
        .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert!(names[1].ends_with(".rerun-1.csv"), "{names:?}");
    assert!(names[2].ends_with(".rerun-2.csv"), "{names:?}");
    let files: Vec<_> = account
        .session_trade_at()
        .iter()
        .map(|at| at.as_ref().map(|at| at.session.path(account.trades_dir())))
        .collect();
    assert_eq!(
        files,
        paths.iter().cloned().map(Some).collect::<Vec<_>>(),
        "one trade per file"
    );
    assert_eq!(
        account.session_position_count(),
        3,
        "a rewound tape never merges two runs' positions"
    );
    let rows = account.session_history_rows();
    let keys: Vec<_> = rows.iter().map(|row| row.session.clone()).collect();
    assert!(keys.iter().all(Option::is_some));
    assert_eq!(
        keys.iter().collect::<std::collections::BTreeSet<_>>().len(),
        3
    );
}

/// Two closes with the same times — the partial exits of one position —
/// are two trades of the file. The live record and a fresh read of the file
/// must name them alike, or a tag set on one lands on the other.
#[test]
fn same_time_closes_are_journaled_as_distinct_trades_of_their_file() {
    let dir = ScratchDir::new("account-same-time-closes");
    let mut account = account(&dir, "PARTIAL");
    let close = take_profit_close();
    assert!(account.journal(&close));
    assert!(account.journal(&close));
    let at: Vec<_> = account
        .session_trade_at()
        .iter()
        .map(|at| at.clone().expect("journaled"))
        .collect();
    assert_eq!((at[0].trade.nth, at[1].trade.nth), (0, 1));
    assert_eq!(at[0].session, at[1].session);
    let loaded = crate::report::load_history(account.trades_dir(), None, &[]);
    let refs: Vec<_> = loaded.rows.iter().map(|row| row.trade_ref).collect();
    assert_eq!(refs, vec![at[0].trade, at[1].trade]);
}

/// A close appended into a file that already holds rows — where the
/// rerun-limit fallback lands, here with a row that does not parse — is
/// counted the way a reader counts that file, not from the account's own
/// writes alone, or its tags land on another trade.
#[test]
fn an_append_into_an_existing_file_counts_its_trades_like_the_reader() {
    let dir = ScratchDir::new("account-append-existing");
    let mut account = account(&dir, "APPEND");
    let close = take_profit_close();
    let folder = dir.path().join("APPEND");
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("20260316-130100.csv");
    let mut text = history::write_header("APPEND", history::SessionSource::Live);
    text.push_str(&history::write_trade(&close));
    text.push_str("not,a,trade\n");
    std::fs::write(&path, text).unwrap();
    account.journal_path = Some(path);
    assert!(account.journal(&close));
    let at = account.session_trade_at()[0].clone().expect("journaled");
    let loaded = crate::report::load_history(account.trades_dir(), None, &[]);
    assert_eq!(loaded.problem_rows, 1, "the bad row is counted, not parsed");
    let refs: Vec<_> = loaded.rows.iter().map(|row| row.trade_ref).collect();
    assert_eq!(refs.len(), 2);
    assert_eq!(at.trade, refs[1], "the writer counts the reader's way");
    assert_eq!(at.trade.nth, 1);
}

/// An MT5 suffix symbol journals under a folder ending in a dot (`US30.`,
/// as `sanitize_symbol` keeps it). Its trades still name their session, and
/// the ledger scoped to that symbol names the same one.
#[test]
fn a_suffix_symbols_trades_are_keyed_to_their_session() {
    let dir = ScratchDir::new("account-suffix-symbol");
    let mut account = account(&dir, "US30.");
    assert!(account.journal(&take_profit_close()));
    let at = account.session_trade_at()[0]
        .clone()
        .expect("keyed to its file");
    assert!(at.session.as_str().starts_with("US30./"), "{}", at.session);
    let loaded = crate::report::load_history(account.trades_dir(), Some("US30."), &[]);
    assert_eq!(loaded.rows[0].session.as_ref(), Some(&at.session));
    assert_eq!(loaded.rows[0].trade_ref, at.trade);
}

/// A saved trade is worth what it is worth: the ledger row, the total and
/// the CSV export read the same money from every tab.
#[test]
fn a_saved_trade_prices_identically_from_any_tab() {
    let dir = ScratchDir::new("catalog-any-tab");
    let mut account = account(&dir, "BTCUSDT");
    account.set_pnl_settings(shipped_settings());
    let trade = ClosedTrade::new(
        Side::Buy,
        Decimal::from(2),
        Decimal::from(100),
        Decimal::from(300),
        1_773_666_000_000,
        1_773_666_060_000,
    );
    let rows = vec![HistoryRow {
        symbol: "WINV26".to_owned(),
        source: None,
        trade: trade.clone(),
        session: None,
        trade_ref: history::TradeRef::default(),
        tags: Vec::new(),
    }];
    let read = |account: &PaperAccount| {
        let reader = account.pnl_reader();
        (
            reader.trade("WINV26", trade.pnl_points, trade.quantity),
            reader.total(rows.iter().map(|row| (row.symbol.as_str(), &row.trade))),
            export_csv(&rows, &account.pnl_book()),
        )
    };
    account.set_feed("metatrader-b3");
    let on_b3 = read(&account);
    assert!(on_b3.0.contains("80.00 BRL"), "{}", on_b3.0);
    assert!(
        on_b3
            .2
            .lines()
            .nth(1)
            .is_some_and(|line| line.ends_with(",200,80,BRL,0,400,")),
        "{}",
        on_b3.2
    );
    for feed in TAB_FEEDS {
        account.set_feed(feed);
        assert_eq!(read(&account), on_b3, "read from a {feed:?} tab");
    }
}

/// A fresh account - a restart - opens its own file beside every earlier
/// one and never touches them: the same replayed tape takes a rerun name,
/// a later session its own stamp.
#[test]
fn a_fresh_account_never_writes_into_an_earlier_sessions_file() {
    let dir = ScratchDir::new("account-fresh-hosts");
    let round_trip = |first: u64, price: i64| {
        let mut account = account(&dir, "FRESH");
        account.set_session_source(history::SessionSource::Replay);
        account.seed(&print(first, price));
        ticket_market(&mut account, Side::Buy, &plain_form());
        account.on_trade(&print(first + 1, price));
        let events = account.dispatch(Command::ClosePosition);
        account.handle_events(events);
        account.on_trade(&print(first + 2, price + 3));
    };
    let names = || {
        let mut names: Vec<String> = std::fs::read_dir(dir.path().join("FRESH"))
            .expect("the symbol folder exists")
            .flatten()
            .filter_map(|entry| entry.file_name().to_str().map(str::to_owned))
            .collect();
        names.sort();
        names
    };

    round_trip(0, 100);
    let first = dir.path().join("FRESH").join(&names()[0]);
    let first_bytes = std::fs::read(&first).expect("readable");
    round_trip(0, 100);
    assert!(names()[1].contains(".rerun-1."), "{:?}", names());
    round_trip(10_000, 200);
    assert_eq!(names().len(), 3, "{:?}", names());
    assert_eq!(std::fs::read(&first).expect("readable"), first_bytes);
    let loaded = crate::report::load_history(dir.path(), Some("FRESH"), &[]);
    assert_eq!(loaded.rows.len(), 3);
    assert!(
        loaded
            .rows
            .iter()
            .all(|row| row.source == Some(history::SessionSource::Replay))
    );
}

/// The saved history is scoped by the symbol folders on disk: the combo
/// lists every traded symbol, and a scope reads only its own folder.
#[test]
fn the_saved_history_scopes_by_symbol_folder() {
    let dir = ScratchDir::new("account-symbol-folders");
    for (symbol, first, price) in [("AAAUSDT", 0, 100), ("BBBUSDT", 100, 200)] {
        let mut account = account(&dir, symbol);
        account.seed(&print(first, price));
        ticket_market(&mut account, Side::Buy, &plain_form());
        account.on_trade(&print(first + 1, price));
        let events = account.dispatch(Command::ClosePosition);
        account.handle_events(events);
        account.on_trade(&print(first + 2, price + 5));
    }
    assert_eq!(
        crate::report::list_symbol_folders(dir.path()),
        vec!["AAAUSDT".to_owned(), "BBBUSDT".to_owned()]
    );
    let all = crate::report::load_history(dir.path(), None, &[]);
    let symbols: Vec<&str> = all.rows.iter().map(|row| row.symbol.as_str()).collect();
    assert_eq!(symbols, vec!["AAAUSDT", "BBBUSDT"]);
    let one = crate::report::load_history(dir.path(), Some("BBBUSDT"), &[]);
    assert_eq!(one.rows.len(), 1);
    assert_eq!(one.rows[0].symbol, "BBBUSDT");
}

#[test]
fn an_acknowledged_broker_mismatch_is_journaled_first_and_own_exposure_elsewhere_never() {
    use quantick_trading::reconcile::{Mismatch, MismatchKind, SymbolSummary};
    let dir = ScratchDir::new("account-reconcile-ack");
    let mut account = PaperAccount::with_trades_dir(dir.path().join("paper"));
    account.set_symbol("ACKX");
    let (venue, script) = crate::fake_broker::broker(quantick_trading::TradeMode::Demo);
    account.attach_broker(venue);
    let unbooked = Mismatch {
        symbol: "ACKX".to_owned(),
        ticket: Some(9),
        kind: MismatchKind::PositionUnbooked {
            broker: Decimal::from(2),
        },
    };
    let elsewhere = Mismatch {
        symbol: "WDOZ26".to_owned(),
        ticket: None,
        kind: MismatchKind::ExposureElsewhere(SymbolSummary::default()),
    };
    script.borrow_mut().reconcile.mismatches = vec![unbooked, elsewhere];
    let refused = account.ack_reconcile(0, 5_000);
    assert_eq!(refused, Err("no broker time yet to name the journal by"));
    account.seed(&print(1, 100));
    account.on_trade(&print(2, 100));
    assert_eq!(
        account.ack_reconcile(1, 5_000),
        Err("the mismatches changed since they were shown")
    );
    // A file where the symbol's folder belongs: the row cannot land.
    let folder = dir.path().join("real-trades").join("ACKX");
    std::fs::create_dir_all(folder.parent().unwrap()).unwrap();
    std::fs::write(&folder, "").unwrap();
    let refused = account.ack_reconcile(0, 5_000);
    assert_eq!(
        refused,
        Err("the adjustment could not be journaled - nothing was acknowledged")
    );
    assert!(script.borrow().reconcile.acked.is_empty(), "nothing acked");

    std::fs::remove_file(&folder).unwrap();
    account
        .ack_reconcile(0, 5_000)
        .expect("journaled, then acked");
    assert_eq!(
        script.borrow().reconcile.acked.len(),
        1,
        "own exposure is never acked"
    );
    assert!(
        account.session_trades().is_empty(),
        "no round trip invented"
    );
    let file = std::fs::read_dir(&folder).unwrap().next().unwrap().unwrap();
    let text = std::fs::read_to_string(file.path()).unwrap();
    let row = "# unattributed broker adjustment acknowledged, P&L unknown without a price, quantity only: {\"symbol\":\"ACKX\",\"ticket\":9,\"kind\":{\"position_unbooked\":{\"broker\":\"2\"}}}";
    assert!(text.contains(row), "{text}");
    assert!(
        !text.contains("WDOZ26"),
        "own exposure elsewhere is no adjustment"
    );
    let parsed = quantick_sim::history::parse(&text).unwrap();
    assert!(parsed.trades.is_empty() && parsed.problems.is_empty());
}

/// With no price yet the row is named by the told time; a journal that cannot
/// be written is said, and a mismatch beside it keeps its own rule.
#[test]
fn an_order_in_doubt_is_acknowledged_without_a_price_or_a_journal() {
    use quantick_trading::reconcile::{Mismatch, MismatchKind};
    let doubt = Mismatch {
        symbol: "ACKX".to_owned(),
        ticket: None,
        kind: MismatchKind::OrderInDoubt {
            tag: "q-1".to_owned(),
            side: Side::Buy,
            volume: Decimal::ONE,
            price: None,
        },
    };
    let unbooked = Mismatch {
        symbol: "ACKX".to_owned(),
        ticket: Some(9),
        kind: MismatchKind::PositionUnbooked {
            broker: Decimal::from(2),
        },
    };
    for (journal, mismatch) in [(true, false), (false, false), (true, true)] {
        let dir = ScratchDir::new("account-doubt-ack");
        let mut account = PaperAccount::with_trades_dir(dir.path().join("paper"));
        account.set_symbol("ACKX");
        let (venue, script) = crate::fake_broker::broker(quantick_trading::TradeMode::Demo);
        account.attach_broker(venue);
        let folder = dir.path().join("real-trades").join("ACKX");
        if !journal {
            std::fs::create_dir_all(folder.parent().unwrap()).unwrap();
            std::fs::write(&folder, "").unwrap();
        }
        script.borrow_mut().reconcile.mismatches = vec![doubt.clone()];
        if mismatch {
            let report = &mut script.borrow_mut().reconcile;
            report.mismatches.push(unbooked.clone());
            report.paused = true;
        }
        let changed = "the mismatches changed since they were shown";
        assert_eq!(account.ack_reconcile(1, 1_700_000_000_000), Err(changed));
        assert!(!folder.is_dir(), "refused, so nothing is journaled");

        let said = account.ack_reconcile(0, 1_700_000_000_000);
        let expected = match (journal, mismatch) {
            (false, _) => {
                Some("order in doubt cleared - not recorded, the journal could not be written")
            }
            (_, true) => Some(
                "order in doubt cleared - the mismatch still waits: the broker view is settling - acknowledge again in a moment",
            ),
            _ => None,
        };
        assert_eq!(said, Ok(expected.map(str::to_owned)));
        let left: Vec<_> = script.borrow().reconcile.unacked().cloned().collect();
        let waits = if mismatch {
            vec![unbooked.clone()]
        } else {
            Vec::new()
        };
        assert_eq!(left, waits, "the doubt is gone, the mismatch is not");
        if journal {
            let file = std::fs::read_dir(&folder).unwrap().next().unwrap().unwrap();
            let name = file.file_name().into_string().unwrap();
            assert!(name.starts_with("20231114"), "{name}");
            let text = std::fs::read_to_string(file.path()).unwrap();
            let row = "# order with no clear answer acknowledged, outcome not known here: ";
            assert!(text.contains(row) && text.contains("q-1"), "{text}");
            assert!(!text.contains("position_unbooked"), "{text}");
        }
    }
}

/// The simulator's file slots never key the broker's closes: its two exits
/// stay one position after a simulator close.
#[test]
fn a_brokers_partial_exits_are_one_position_after_a_simulator_close() {
    let dir = ScratchDir::new("account-broker-positions");
    let mut account = account(&dir, "MIXED");
    account.seed(&print(0, 100));
    ticket_market(&mut account, Side::Buy, &plain_form());
    account.on_trade(&print(1, 100));
    let _ = account.close_position();
    account.on_trade(&print(2, 103));
    assert_eq!(account.session_position_count(), 1);

    let (venue, _script) = crate::fake_broker::broker(quantick_trading::TradeMode::Demo);
    account.attach_broker(venue);
    account.seed(&print(3, 100));
    let two = TicketForm {
        quantity: Ok(Decimal::TWO),
        ..plain_form()
    };
    ticket_market(&mut account, Side::Buy, &two);
    account.on_trade(&print(4, 100));
    let events = account
        .venue_mut()
        .close(CloseAmount::Partial(Decimal::ONE));
    account.handle_events(events);
    account.on_trade(&print(5, 101));
    let _ = account.close_position();
    account.on_trade(&print(6, 102));

    assert_eq!(account.session_trades().len(), 2, "the broker's two exits");
    assert_eq!(account.session_position_count(), 1);
}
