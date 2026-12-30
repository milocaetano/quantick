use super::*;
use crate::report::readout::LedgerTotals;
use quantick_engine::Side;
use quantick_sim::history::SessionSource;

#[test]
fn a_hook_scope_reads_chart_all_or_a_symbol_and_blank_is_none() {
    assert_eq!(LedgerScope::from_hook(" chart "), Some(LedgerScope::Chart));
    assert_eq!(LedgerScope::from_hook("all"), Some(LedgerScope::All));
    let symbol = LedgerScope::Symbol("WINZ25".to_owned());
    assert_eq!(LedgerScope::from_hook("WINZ25"), Some(symbol));
    assert_eq!(LedgerScope::from_hook("  "), None);
}

fn trade_at(closed_ms: i64, pnl: i64) -> ClosedTrade {
    ClosedTrade::new(
        Side::Buy,
        Decimal::ONE,
        Decimal::from(100),
        Decimal::from(100 + pnl),
        closed_ms - 1000,
        closed_ms,
    )
}

/// Everything a trader must be able to read off one ledger row: which
/// market, when on the clock, how long, and why it ended — plus the
/// date, which rides the row's right-hand stamp rather than the detail
/// line so the two can only ever collide where the elision shows.
#[test]
fn a_ledger_row_names_its_market_its_clock_its_age_and_its_ending() {
    let utc = TzOffset::new(0);
    let mut trade = trade_at(1_773_666_068_000, -25);
    trade.opened_ms = trade.closed_ms - 246_000;
    trade.exit_reason = quantick_trading::ExitReason::TakeProfit;
    // The detail line spends every character it has on the reason:
    // the instrument rides the head line and the date the right-hand
    // stamp, precisely so "take profit" is never cut to "take prof…".
    assert_eq!(
        trade_detail_parts(&trade, utc),
        ["13:01:08", "04:06", "take profit"]
    );
    assert_eq!(
        CivilDate::from_ms(trade.closed_ms, utc).short(),
        "16 Mar",
        "the stamp opposite the detail carries the date"
    );
    assert_eq!(
        CivilDate::from_ms(trade.closed_ms, utc).long(),
        "Mon 16 Mar 2026",
        "and the day header above it carries the year"
    );
    // The display timezone moves the clock and the stamp together.
    assert_eq!(
        trade_detail_parts(&trade, TzOffset::new(-180)),
        ["10:01:08", "04:06", "take profit"]
    );
    assert_eq!(
        CivilDate::from_ms(trade.closed_ms, TzOffset::new(-180)).short(),
        "16 Mar"
    );
}
/// One saved close as a whole trade's row.
fn item<'a>(symbol: &'a str, trade: &'a ClosedTrade, meta: TradeMeta<'a>) -> Item<'a> {
    let exit = Exit {
        trade,
        live: None,
        meta,
    };
    Item::new(symbol, vec![exit]).unwrap()
}
fn plain_items<'a>(items: &[(&'a str, &'a ClosedTrade)]) -> Vec<Item<'a>> {
    items
        .iter()
        .map(|&(symbol, trade)| {
            let meta = TradeMeta {
                session: None,
                trade_ref: Default::default(),
                source: None,
                tags: &[],
                pnl: PnlReader::plain().of(symbol),
            };
            item(symbol, trade, meta)
        })
        .collect()
}
fn push_plain<'a>(
    rows: &mut Vec<LedgerRow<'a>>,
    items: &'a [Item<'a>],
    tz: TzOffset,
    collapsed_days: &std::collections::BTreeSet<i64>,
) {
    let sessions = std::collections::BTreeSet::new();
    let labels = std::collections::BTreeMap::new();
    let view = GroupView {
        collapsed_days,
        collapsed_sessions: &sessions,
        focused: None,
        editing: None,
        labels: &labels,
        live: &sessions,
        expanded: &Default::default(),
        tz,
    };
    push_groups(rows, items, &view, &mut false);
}
#[test]
fn the_ledger_builds_a_bounded_number_of_rows_however_deep_the_history() {
    let tz = TzOffset::new(-180);
    let day = CivilDate::from_ymd(2026, 8, 17);
    // Five thousand saved trades over fifty days.
    let saved: Vec<ClosedTrade> = (0..5_000)
        .map(|index| {
            trade_at(
                day.offset_days(-(index / 100)).start_ms(tz) + (index % 100) * 60_000,
                1,
            )
        })
        .collect();
    let items: Vec<(&str, &ClosedTrade)> = saved.iter().map(|trade| ("WINV26", trade)).collect();

    let page = LedgerPage::of(items.len(), 1);
    assert_eq!(page.shown, LEDGER_PAGE_TRADES);
    assert_eq!(page.remaining, 4_950, "and the control says so out loud");
    let mut rows = Vec::new();
    let plain = plain_items(&items[..page.shown]);
    push_plain(&mut rows, &plain, tz, &std::collections::BTreeSet::new());
    // Fifty trades plus at most one day caption each — nowhere near
    // the five thousand rows the pre-paging ledger would have built.
    assert!(
        rows.len() <= 2 * LEDGER_PAGE_TRADES,
        "{} rows for a page of {LEDGER_PAGE_TRADES}",
        rows.len()
    );
    // Revealing pages grows the list by one page at a time, never all
    // at once.
    let deeper = LedgerPage::of(items.len(), 2);
    assert_eq!(deeper.shown - page.shown, LEDGER_PAGE_TRADES);

    // And the strip under the list is summed with the load, not on the
    // frame: the totals are a stored value, so the frame reads them
    // rather than walking five thousand trades to print one line.
    let totals = LedgerTotals::of_trades(PnlReader::plain(), "X", saved.iter());
    assert_eq!(totals.trades, 5_000);
    assert_eq!(totals.wins, 5_000, "every fixture trade is a winner");
    assert_eq!(totals.net.grouped(), Decimal::from(5_000));
    assert_eq!(totals.win_rate(), Some(100));
    // Nothing saved plus this session's own trades still adds up.
    assert_eq!(
        LedgerTotals::default().plus(&totals),
        totals,
        "an empty half must be the identity"
    );
    assert_eq!(LedgerTotals::default().win_rate(), None, "0/0 is not 0%");
}
#[test]
fn ledger_rows_open_a_new_day_caption_when_the_day_changes() {
    let tz = TzOffset::new(-180);
    let day = CivilDate::from_ymd(2026, 8, 17);
    // Newest first, the order the ledger cuts in.
    let items = [
        (
            "WINV26",
            trade_at(day.offset_days(1).start_ms(tz) + 3_600_000, 8),
        ),
        ("WINV26", trade_at(day.end_ms(tz) - 1, -25)),
        ("WINV26", trade_at(day.start_ms(tz) + 60_000, 139)),
    ];
    let items: Vec<(&str, &ClosedTrade)> = items
        .iter()
        .map(|(symbol, trade)| (*symbol, trade))
        .collect();
    let mut rows = Vec::new();
    let plain = plain_items(&items);
    push_plain(&mut rows, &plain, tz, &std::collections::BTreeSet::new());
    assert_eq!(rows.len(), 5, "two day captions over three trades");
    match &rows[0] {
        LedgerRow::Day(date, count, net, folded, _) => {
            assert_eq!(*date, day.offset_days(1));
            assert_eq!(*count, 1);
            assert_eq!(net.0, Decimal::from(8));
            assert!(!*folded);
        }
        _ => panic!("the list opens on a day caption"),
    }
    assert!(matches!(rows[1], LedgerRow::Trade(_)));
    match &rows[2] {
        LedgerRow::Day(date, count, net, _, _) => {
            assert_eq!(*date, day);
            assert_eq!(*count, 2, "both of the 17th's trades");
            assert_eq!(net.0, Decimal::from(114), "and what the day netted");
        }
        _ => panic!("the next day opens its own caption"),
    }
    assert!(matches!(rows[3], LedgerRow::Trade(_)));
    assert!(matches!(rows[4], LedgerRow::Trade(_)));

    // Folded, the 17th keeps its caption — with its count and its net
    // intact — and contributes no trade rows at all.
    let mut folded_days = std::collections::BTreeSet::new();
    folded_days.insert(day.day_number());
    let mut rows = Vec::new();
    push_plain(&mut rows, &plain, tz, &folded_days);
    assert_eq!(rows.len(), 3, "two captions and only the open day's row");
    match &rows[2] {
        LedgerRow::Day(date, count, net, folded, _) => {
            assert_eq!(*date, day);
            assert!(*folded, "and it says it is folded");
            assert_eq!(*count, 2, "a folded day still counts its trades");
            assert_eq!(net.0, Decimal::from(114), "and still states its net");
        }
        _ => panic!("a folded day keeps its caption"),
    }
}
#[test]
fn an_inline_edit_row_stands_once_however_many_days_its_session_spans() {
    use crate::report::sessions::SessionKey;
    let tz = TzOffset::new(0);
    let day = 86_400_000_i64;
    let a = SessionKey::parse("X/a.csv").unwrap();
    let b = SessionKey::parse("X/b.csv").unwrap();
    let trades = [
        trade_at(2 * day + 10, 1),
        trade_at(2 * day + 5, 2),
        trade_at(day + 10, 3),
        trade_at(day + 5, 4),
    ];
    let items: Vec<Item<'_>> = trades
        .iter()
        .zip([&a, &b, &a, &b])
        .map(|(trade, key)| {
            item(
                "X",
                trade,
                TradeMeta {
                    session: Some(key),
                    trade_ref: Default::default(),
                    source: None,
                    tags: &[],
                    pnl: PnlReader::plain().of("X"),
                },
            )
        })
        .collect();
    let none = std::collections::BTreeSet::new();
    let labels = std::collections::BTreeMap::new();
    let view = GroupView {
        collapsed_days: &none,
        collapsed_sessions: &std::collections::BTreeSet::new(),
        focused: None,
        editing: Some(&a),
        labels: &labels,
        live: &std::collections::BTreeSet::new(),
        expanded: &Default::default(),
        tz,
    };
    let mut rows = Vec::new();
    push_groups(&mut rows, &items, &view, &mut false);
    let count = |pick: fn(&LedgerRow<'_>) -> bool| rows.iter().filter(|row| pick(row)).count();
    assert_eq!(count(|row| matches!(row, LedgerRow::Inline)), 1);
    assert_eq!(count(|row| matches!(row, LedgerRow::SessionHead(_))), 3);
    assert_eq!(count(|row| matches!(row, LedgerRow::Day(..))), 2);
}

/// The trader's day: two Live sessions in an open day, then a folded
/// day. Each session's header names its span from first entry to last
/// exit and its leading figure; every row knows its card and its box.
#[test]
fn two_sessions_nest_in_their_day_card_and_a_folded_day_closes_its_own() {
    use crate::report::sessions::SessionKey;
    let tz = TzOffset::new(0);
    let day = CivilDate::from_ymd(2026, 11, 9).start_ms(tz);
    let minute = 60_000;
    let at = |opened: i64, closed: i64, pnl| ClosedTrade {
        opened_ms: day + opened * minute,
        ..trade_at(day + closed * minute, pnl)
    };
    let early = SessionKey::parse("WINZ26/early.csv").unwrap();
    let late = SessionKey::parse("WINZ26/late.csv").unwrap().for_broker();
    let older = SessionKey::parse("WINZ26/older.csv").unwrap();
    // Newest first: the late session, the early one, then a day before.
    let trades = [
        at(14 * 60 + 57, 15 * 60 + 7, 44),
        at(13 * 60 + 17, 13 * 60 + 56, -277),
        at(12 * 60 + 16, 12 * 60 + 19, -55),
        at(-600, -590, 5),
    ];
    let keys = [&late, &early, &early, &older];
    let items: Vec<Item<'_>> = trades
        .iter()
        .zip(keys)
        .map(|(trade, key)| {
            item(
                "WINZ26",
                trade,
                TradeMeta {
                    session: Some(key),
                    trade_ref: Default::default(),
                    source: Some(SessionSource::Live),
                    tags: &[],
                    pnl: PnlReader::plain().of("WINZ26"),
                },
            )
        })
        .collect();
    // The labels the cut builds: one per session, from its trades.
    let labels = crate::report::sessions::session_labels(
        None,
        items.iter().map(|item| {
            let meta = item.pick().meta;
            (meta.session.unwrap(), meta.source, &item.total)
        }),
        tz,
    );
    let folded: std::collections::BTreeSet<i64> =
        [CivilDate::from_ms(day - 1, tz).day_number()].into();
    let none = std::collections::BTreeSet::new();
    let view = GroupView {
        collapsed_days: &folded,
        collapsed_sessions: &none,
        focused: None,
        editing: None,
        labels: &labels,
        live: &none,
        expanded: &Default::default(),
        tz,
    };
    let mut rows = vec![LedgerRow::Header("EARLIER SESSIONS", 4)];
    push_groups(&mut rows, &items, &view, &mut false);
    rows.push(LedgerRow::More(3));

    let titles: Vec<(&str, &str, &str)> = rows
        .iter()
        .filter_map(|row| match row {
            LedgerRow::SessionHead(head) => Some((
                head.title.as_str(),
                head.net.1.0.as_str(),
                head.net.1.1.as_str(),
            )),
            _ => None,
        })
        .collect();
    assert_eq!(
        titles,
        [
            ("Live · 14:57–15:07", "+44 pts/ct", "— set pt value"),
            ("Live · 12:16–13:56", "-332 pts/ct", "— set pt value")
        ],
        "start to last exit, with both primary and secondary figures"
    );
    assert_eq!(
        titles[1].0, labels[&early].text,
        "the header writes the label the search and the delete confirm read"
    );
    use crate::report::scope::ReportOrigin::{Broker, Simulator};
    let origins: Vec<&[_]> = rows
        .iter()
        .filter_map(|row| match row {
            LedgerRow::Day(.., origins) => Some(origins.as_slice()),
            _ => None,
        })
        .collect();
    assert_eq!(
        origins,
        [&[Simulator, Broker][..], &[Simulator][..]],
        "each day offers a report per origin it holds, folded or not"
    );

    let ends = |opens, closes| Some([opens, closes]);
    let row = |day, session, spaced| RowNest {
        day,
        session,
        spaced,
    };
    let nests = nesting(&rows);
    assert_eq!(nests.len(), rows.len());
    let expected = [
        row(None, None, true),                             // caption
        row(ends(true, false), None, false),               // Mon 09
        row(ends(false, false), ends(true, false), false), // late
        row(ends(false, false), ends(false, true), false),
        row(ends(false, false), ends(true, false), false), // early
        row(ends(false, false), ends(false, false), false),
        row(ends(false, true), ends(false, true), false),
        row(ends(true, true), None, true), // folded Sun 08, the last card
        row(None, None, true),             // show older
    ];
    assert_eq!(nests, expected);
}

/// A trade row writes its side, round trip and clock; its figures
/// apart, one per line; no date, which its day's card carries.
#[test]
fn a_trade_row_writes_its_figures_apart_and_leaves_the_date_to_its_card() {
    let tz = TzOffset::new(0);
    let mut trade = trade_at(
        CivilDate::from_ymd(2026, 11, 9).start_ms(tz) + 47_863_000,
        -277,
    );
    trade.side = Side::Sell;
    trade.quantity = Decimal::TWO;
    trade.opened_ms = trade.closed_ms - 2_314_000;
    let tags = ["fade".to_owned()];
    let meta = TradeMeta {
        session: None,
        trade_ref: Default::default(),
        source: None,
        tags: &tags,
        pnl: PnlReader::plain().of("WINZ26"),
    };
    let row = item("WINZ26", &trade, meta);
    let words = TradeWords::closed(&row, "WINZ26", tz, false);
    assert_eq!(words.head, "SHORT 2");
    assert_eq!(words.route, "100 → -177");
    assert_eq!(words.symbol, None);
    assert_eq!(words.detail, ["13:17:43", "38:34", "#fade"]);
    assert_eq!(
        words.pnl,
        ("-138.5 pts".to_owned(), "— set pt value".to_owned()),
        "one figure per contract: the size is in the row's head"
    );
    assert_eq!(
        meta.pnl.closed(&trade),
        "-138.5 pts × 2 · — set pt value",
        "the one-line readout is cut from the same split"
    );
}

/// A row and its exit line write a trade's prices in the trade's own decimals,
/// whatever the chart's; index and two-decimal markets read as before.
#[test]
fn a_trade_writes_its_prices_in_its_own_decimals() {
    let third = "0.0018002666666666666666666667";
    for (symbol, entry, exit, route) in [
        (
            "ABCUSDT",
            "0.00180026",
            "0.0018002",
            ["0.00180026", "0.00180020"],
        ),
        ("ABCUSDT", "1.23456", "1.23478", ["1.23456", "1.23478"]),
        ("ABCUSDT", third, "0.00180031", ["0.00180027", "0.00180031"]),
        ("BTCUSDT", "75099.03", "75070.10", ["75099.03", "75070.1"]),
        ("WINZ26", "173605", "173662", ["173605", "173662"]),
        ("WINZ26", "211980.625", "211855", ["211980.62", "211855"]),
        ("WINFUT", "211980.625", "211855", ["211980.62", "211855"]),
        ("WDOFUT", "5400.625", "5401.5", ["5400.62", "5401.5"]),
        ("BTCUSDT", "75099.035", "75070.1", ["75099.04", "75070.1"]),
    ] {
        let trade = ClosedTrade {
            entry_price: entry.parse().unwrap(),
            exit_price: exit.parse().unwrap(),
            ..trade_at(1_773_666_068_000, 1)
        };
        let meta = TradeMeta {
            session: None,
            trade_ref: Default::default(),
            source: None,
            tags: &[],
            pnl: PnlReader::plain().of(symbol),
        };
        let row = item(symbol, &trade, meta);
        let tz = TzOffset::new(0);
        let words = TradeWords::closed(&row, "BTCUSDT", tz, false);
        assert_eq!(words.route, route.join(" → "), "{symbol}");
        let line = row.exits[0].words(tz).text;
        assert!(line.contains(&format!("→ {} ·", route[1])), "{line}");
    }
}

/// The account mode left the row for its hover; it must stay reachable.
#[test]
fn a_broker_trades_hover_states_its_account_mode() {
    let trade = trade_at(1_773_666_068_000, -25);
    for mode in ["demo", "real", "unknown"] {
        let text = format!(
            "{}# account={mode}\n{}",
            quantick_sim::history::write_header("WINZ26", SessionSource::parse("broker").unwrap()),
            quantick_sim::history::write_trade(&trade)
        );
        let meta = TradeMeta {
            session: None,
            trade_ref: Default::default(),
            source: quantick_sim::history::parse(&text).unwrap().sources[0],
            tags: &[],
            pnl: PnlReader::plain().of("WINZ26"),
        };
        let row = item("WINZ26", &trade, meta);
        let hover = TradeWords::closed(&row, "WINZ26", TzOffset::new(0), false).hover;
        assert!(hover.contains(&mode.to_uppercase()), "{hover}");
    }
}

/// A row names its market only where it is not the chart's, compared
/// as the journal's folders spell them, whatever the list's scope.
#[test]
fn a_trade_row_names_its_instrument_only_where_it_is_not_the_charts() {
    assert_eq!(shown_symbol("WINZ26", "WINZ26"), None);
    assert_eq!(shown_symbol("WDOZ26", "WINZ26"), Some("WDOZ26"));
    assert_eq!(
        shown_symbol("WIN_N", "WIN@N"),
        None,
        "the folder's spelling of the chart's own market"
    );
    assert_eq!(shown_symbol("WINZ26", ""), Some("WINZ26"));
}

/// The pinned position is this session's: it says Live or Replay, never
/// the unrecorded `?`, and lays its figures out like a closed row.
#[test]
fn the_open_row_names_its_source_and_splits_its_figures() {
    use crate::format::PositionSummary;
    let open = OpenRow {
        summary: PositionSummary {
            side: Side::Buy,
            quantity: Decimal::TWO,
            avg_price: Decimal::from(100),
            open_points: Some(Decimal::from(30)),
            stop_loss: None,
            take_profit: None,
            laddered: false,
            last_read: false,
        },
        mark_price: Some(Decimal::from(115)),
        held_ms: Some(90_000),
        source: SessionSource::Replay,
        prices: crate::format::Prices { decimals: 4 },
    };
    let pnl = PnlReader::plain().of("WINZ26");
    let words = TradeWords::open(&open, pnl, "WINZ26");
    assert_eq!(words.source, Some(SessionSource::Replay));
    assert_eq!(words.symbol, None);
    assert_eq!(words.route, "100.0000 → 115.0000");
    assert_eq!(words.pnl, pnl.row_split(Decimal::from(30), Decimal::TWO));
    assert_eq!(words.pnl.0, "+15 pts");
    assert_eq!(words.pnl.1, crate::pnl::UNSET_MONEY);
    let row_text = words.row_text("▷", "");
    assert_eq!(
        (row_text.lead, row_text.behind),
        ("+15 pts", crate::pnl::UNSET_MONEY)
    );

    assert_eq!(words.head, "LONG 2");

    // Before a mark there is no figure to write.
    let unmarked = OpenRow {
        summary: PositionSummary {
            open_points: None,
            last_read: true,
            ..open.summary
        },
        ..open
    };
    let words = TradeWords::open(&unmarked, pnl, "WDOZ26");
    assert_eq!(words.pnl, (String::new(), String::new()));
    assert_eq!(words.head, "LONG 2 (last read)");
    assert_eq!(
        words.symbol,
        Some("WINZ26"),
        "another chart's position names it"
    );
}

#[test]
fn a_trade_outside_any_session_sits_loose_in_its_card() {
    let tz = TzOffset::new(0);
    let trades = [trade_at(10 * 60_000, 3), trade_at(5 * 60_000, -1)];
    let items: Vec<(&str, &ClosedTrade)> = trades.iter().map(|trade| ("X", trade)).collect();
    let plain = plain_items(&items);
    let mut rows = Vec::new();
    push_plain(&mut rows, &plain, tz, &std::collections::BTreeSet::new());
    let nests = nesting(&rows);
    assert_eq!(nests[1].session, None, "no file, no box");
    assert_eq!(nests[2].day, Some([false, true]));
    assert!(
        nests[2].spaced,
        "the list's last card leaves a gap under it"
    );
    assert_eq!(session_title("Replay", None, tz), "Replay");
}

#[test]
fn the_ledger_reveals_saved_history_one_page_at_a_time() {
    let page = LedgerPage::of(120, 1);
    assert_eq!(page.shown, LEDGER_PAGE_TRADES);
    assert_eq!(page.remaining, 120 - LEDGER_PAGE_TRADES);
    let page = LedgerPage::of(120, 2);
    assert_eq!(page.shown, 2 * LEDGER_PAGE_TRADES);
    assert_eq!(page.remaining, 120 - 2 * LEDGER_PAGE_TRADES);
    // The last page shows the tail and offers nothing more.
    let page = LedgerPage::of(120, 3);
    assert_eq!(page.shown, 120);
    assert_eq!(page.remaining, 0);
    let page = LedgerPage::of(120, 99);
    assert_eq!(page.shown, 120, "extra pages cannot invent trades");
    assert_eq!(page.remaining, 0);
    // A short history fits in one page and never offers "show older".
    let page = LedgerPage::of(7, 1);
    assert_eq!((page.shown, page.remaining), (7, 0));
    // Page zero is treated as one: the ledger always shows something.
    assert_eq!(LedgerPage::of(7, 0), LedgerPage::of(7, 1));
    assert_eq!(
        LedgerPage::of(0, 1),
        LedgerPage {
            shown: 0,
            remaining: 0
        }
    );
}

/// The ledger lists the chart's instrument, one the trader names, or
/// all of them — and the picker's label always says which.
#[test]
fn the_ledger_lists_the_chart_a_named_market_or_all_of_them() {
    assert_eq!(LedgerScope::Chart.folder("BTCUSDT"), Some("BTCUSDT"));
    assert_eq!(
        LedgerScope::Symbol("WINV26".to_owned()).folder("BTCUSDT"),
        Some("WINV26"),
        "a named market does not follow the chart"
    );
    assert_eq!(LedgerScope::All.folder("BTCUSDT"), None, "the whole folder");
    assert_eq!(LedgerScope::Chart.label("BTCUSDT"), "This chart · BTCUSDT");
    assert_eq!(
        LedgerScope::Chart.label(""),
        "This chart",
        "before a feed settles there is no market to name"
    );
    assert_eq!(
        LedgerScope::Symbol("WINV26".to_owned()).label("BTCUSDT"),
        "WINV26"
    );
    assert_eq!(LedgerScope::All.label("BTCUSDT"), "All symbols");
}

/// A trade left by two exits is one row; opened, one line per exit saying
/// how many contracts left.
#[test]
fn a_grouped_trade_is_one_row_that_opens_to_its_exits() {
    let tz = TzOffset::new(0);
    let short = |quantity: i64, exit: i64, closed_ms: i64| ClosedTrade {
        opened_ms: 1_000,
        closed_ms,
        ..ClosedTrade::new(
            Side::Sell,
            Decimal::from(quantity),
            Decimal::from(170_000),
            Decimal::from(exit),
            1_000,
            closed_ms,
        )
    };
    let closes = [short(2, 169_850, 2_000), short(1, 169_700, 3_000)];
    let pnl = PnlReader::plain().of("WINZ26");
    let meta = TradeMeta {
        session: None,
        trade_ref: Default::default(),
        source: None,
        tags: &[],
        pnl,
    };
    let exits = closes
        .iter()
        .map(|trade| Exit {
            trade,
            live: None,
            meta,
        })
        .collect();
    let grouped = Item::new("WINZ26", exits).unwrap();
    let words = TradeWords::closed(&grouped, "WINZ26", tz, false);
    assert_eq!(words.head, "SHORT 3");
    assert_eq!(words.route, "170000 → 169800");
    assert_eq!(words.detail[2], "2 exits");
    assert_eq!(words.caret, Some(false));
    assert!(
        words
            .hover
            .starts_with("One trade with 2 exits. Click to see each one"),
        "{}",
        words.hover
    );
    assert!(
        grouped.exits[0]
            .words(tz)
            .text
            .starts_with("out 2 → 169850 · "),
        "{}",
        grouped.exits[0].words(tz).text
    );

    let items = [grouped];
    let none = std::collections::BTreeSet::new();
    let labels = std::collections::BTreeMap::new();
    let open = std::collections::BTreeSet::from([items[0].position()]);
    for (expanded, lines) in [(&Default::default(), 0), (&open, 2)] {
        let view = GroupView {
            collapsed_days: &none,
            collapsed_sessions: &Default::default(),
            focused: None,
            editing: None,
            labels: &labels,
            live: &Default::default(),
            expanded,
            tz,
        };
        let mut rows = Vec::new();
        push_groups(&mut rows, &items, &view, &mut false);
        let exits = rows
            .iter()
            .filter(|row| matches!(row, LedgerRow::Exit(..)))
            .count();
        assert_eq!(exits, lines);
    }
}
