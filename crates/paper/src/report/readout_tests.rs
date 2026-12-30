// The report worded per figure: ledger totals per currency, the equity
// walk in money, points per contract and grouped points, and the honest
// fallback where money cannot be plotted.

use std::collections::BTreeMap;
use std::sync::Arc;

use quantick_appearance::ResolvedTheme;
use quantick_engine::Side;
use quantick_engine::civil::TzOffset;
use quantick_sim::history;

use super::*;
use crate::instruments::InstrumentCatalog;
use crate::pnl::{PnlBook, PnlSettings, UNSET_MONEY};
use crate::report::row_scene::tiles;
use crate::report::{LoadedHistory, ReportPeriod, SourceFilter};
use crate::risk_sizing::InstrumentBook;

const CATALOG: &str = r#"
version = 1

[instruments."WIN*"]
currency = "BRL"
point_value = "0.20"
size_step = "1"
min_size = "1"
price_unit = "points"

[instruments.BTCUSDT]
currency = "USDT"
point_value = "1"
size_step = "0.00001"
min_size = "0.00001"
price_unit = "quote"
"#;

fn d(text: &str) -> Decimal {
    Decimal::from_str_exact(text).expect("test decimal literal")
}

fn row(symbol: &str, closed_ms: i64, pnl_points: &str, quantity: &str) -> HistoryRow {
    let trade = ClosedTrade {
        pnl_points: d(pnl_points),
        ..ClosedTrade::new(
            Side::Buy,
            d(quantity),
            d("100"),
            d("100"),
            closed_ms - 1,
            closed_ms,
        )
    };
    HistoryRow {
        symbol: symbol.to_owned(),
        source: None,
        trade_ref: history::TradeRefs::default().next(&trade),
        trade,
        session: None,
        tags: Vec::new(),
    }
}

/// One fixture world: the catalog above, nothing declared, and a choice.
struct World {
    declared: InstrumentBook,
    catalog: Arc<InstrumentCatalog>,
    settings: PnlSettings,
}

impl World {
    fn new(chosen: Option<PnlPrimary>) -> Self {
        let catalog = Arc::new(InstrumentCatalog::parse(CATALOG).expect("fixture catalog"));
        Self {
            declared: InstrumentBook::new(),
            settings: PnlSettings {
                catalog: Arc::clone(&catalog),
                chosen,
                ..PnlSettings::default()
            },
            catalog,
        }
    }

    fn reader(&self) -> PnlReader<'_> {
        PnlReader {
            book: PnlBook {
                declared: &self.declared,
                catalog: &self.catalog,
                feed: "",
            },
            settings: &self.settings,
        }
    }
}

/// Two winners and a loser on the mini index: +200 pts on 2, -100 on 1,
/// +50 on 1.
fn win_rows() -> Vec<HistoryRow> {
    vec![
        row("WINZ26", 1_000, "400", "2"),
        row("WINZ26", 2_000, "-100", "1"),
        row("WINZ26", 3_000, "50", "1"),
    ]
}

#[test]
fn the_ledger_totals_keep_each_currency_apart() {
    let world = World::new(None);
    let rows = vec![
        row("WINZ26", 1_000, "400", "2"),
        row("BTCUSDT", 2_000, "60", "0.5"),
    ];
    let totals = LedgerTotals::of_rows(world.reader(), &rows);
    assert_eq!((totals.trades, totals.wins), (2, 2));
    assert_eq!(totals.win_rate(), Some(100));
    let money: BTreeMap<String, Decimal> = totals
        .net
        .money()
        .expect("both are priced")
        .iter()
        .map(|(currency, amount)| (currency.code().to_owned(), *amount))
        .collect();
    assert_eq!(
        money,
        BTreeMap::from([("BRL".to_owned(), d("80")), ("USDT".to_owned(), d("60"))]),
        "reais and tether are never added together"
    );
    assert_eq!(
        world.reader().word(&totals.net),
        "+80.00 BRL / +60.00 USDT · mixed units"
    );
    assert_eq!(
        LedgerTotals::default().plus(&totals),
        totals,
        "an empty half must be the identity"
    );
    let session = LedgerTotals::of_trades(world.reader(), "WINZ26", [&rows[0].trade]);
    assert_eq!(
        world.reader().word(&totals.plus(&session).net),
        "+160.00 BRL / +60.00 USDT · mixed units",
        "the session's half folds into the saved one per currency"
    );
    assert_eq!(LedgerTotals::default().win_rate(), None, "0/0 is not 0%");
}

#[test]
fn the_strip_sums_what_is_in_scope_and_says_what_is_held_back() {
    let world = World::new(None);
    let rows = vec![
        row("WINZ26", 1_000, "400", "2"),
        row("WINZ26", 2_000, "-100", "1"),
    ];
    let mut saved = LedgerTotals::of_rows(world.reader(), &rows);
    let own = [rows[0].trade.clone()];
    let whole = LedgerScopeTotals::Whole {
        symbol: "WINZ26",
        own: &own,
        at: &[],
    };
    let all = saved.in_scope(world.reader(), Some(&rows), whole);
    assert_eq!((all.trades, all.wins), (3, 2));
    assert_eq!(all.summary(false, 3), "3 trades · 67% win");
    let cut = LedgerScopeTotals::Cut {
        kept: &[vec![1]],
        live: Vec::new(),
    };
    let kept = saved.in_scope(world.reader(), Some(&rows), cut);
    assert_eq!(kept.summary(true, 1), "1 trades · 0% win · 1 listed");
    assert_eq!(LedgerTotals::default().summary(false, 0), "0 trades");
}

#[test]
fn a_ledger_total_with_an_unpriced_trade_is_never_a_partial_money_sum() {
    let world = World::new(Some(PnlPrimary::Money));
    let rows = vec![
        row("WINZ26", 1_000, "400", "2"),
        row("XYZ", 2_000, "5", "1"),
    ];
    let totals = LedgerTotals::of_rows(world.reader(), &rows);
    assert_eq!(totals.net.money(), None);
    assert_eq!(
        world.reader().word(&totals.net),
        format!("{UNSET_MONEY} · mixed units")
    );
    let world = World::new(None);
    assert_eq!(
        world.reader().word(&totals.net),
        format!("{UNSET_MONEY} · mixed units"),
        "points of two instruments never add up, choice or not"
    );
}

#[test]
fn the_equity_walk_follows_the_chosen_figure() {
    let rows = win_rows();
    let cases = [
        (
            PnlPrimary::Money,
            ["0", "80", "60", "70"],
            "BRL",
            "+80.00 BRL",
            "-20.00 BRL",
        ),
        (
            PnlPrimary::PointsPerContract,
            ["0", "200", "100", "150"],
            "pts/ct",
            "+200 pts/ct",
            "-100 pts/ct",
        ),
        (
            PnlPrimary::PointsTimesQty,
            ["0", "400", "300", "350"],
            "pts",
            "+400 pts",
            "-100 pts",
        ),
    ];
    for (primary, points, unit, first, drawdown) in cases {
        let world = World::new(Some(primary));
        let reader = world.reader();
        let total = reader.sum(rows.iter().map(|row| (row.symbol.as_str(), &row.trade)));
        let walks = EquityWalks::read(&rows, reader, &total);
        let walk = &walks.walks()[0];
        let expected: Vec<Decimal> = points.iter().map(|text| d(text)).collect();
        assert_eq!(walk.points, expected, "{primary:?}");
        assert_eq!(walk.primary, primary);
        assert_eq!(walk.unit, unit);
        assert_eq!(walk.fallback, None);
        assert_eq!(walk.text(1), first);
        assert_eq!(walk.caption(), format!("REALIZED EQUITY · {unit}"));
        assert_eq!(
            walk.drawdown.map(|(peak, trough, _)| (peak, trough)),
            Some((1, 2))
        );
        assert_eq!(walk.drawdown_text(), drawdown);
    }
}

#[test]
fn the_equity_walk_falls_back_to_grouped_points_and_says_why() {
    let world = World::new(Some(PnlPrimary::Money));
    let reader = world.reader();
    let rows = vec![row("XYZ", 1_000, "5", "1"), row("XYZ", 2_000, "-3", "1")];
    let total = reader.sum(rows.iter().map(|row| (row.symbol.as_str(), &row.trade)));
    let walks = EquityWalks::read(&rows, reader, &total);
    let walk = &walks.walks()[0];
    assert_eq!(walk.primary, PnlPrimary::PointsTimesQty);
    assert_eq!(walk.fallback, Some("pt value unset"));
    assert_eq!(walk.points, vec![d("0"), d("5"), d("2")]);
    assert!(
        walk.caption().ends_with("(pt value unset)"),
        "the curve says why it is not in money: {}",
        walk.caption()
    );
}

fn walks_of(rows: &[HistoryRow], world: &World) -> EquityWalks {
    let reader = world.reader();
    let total = reader.sum(rows.iter().map(|row| (row.symbol.as_str(), &row.trade)));
    EquityWalks::read(rows, reader, &total)
}

/// Mini index in reais and bitcoin in tether: one curve per currency, each
/// over the whole trade axis, flat where the other's trade closes — never a
/// sum across them, never no curve at all.
#[test]
fn a_walk_over_mixed_currencies_plots_one_curve_per_currency() {
    let rows = vec![
        row("WINZ26", 1_000, "400", "2"),
        row("BTCUSDT", 2_000, "60", "0.5"),
        row("WINZ26", 3_000, "-100", "1"),
    ];
    let walks = walks_of(&rows, &World::new(Some(PnlPrimary::Money)));
    let [brl, usdt] = walks.walks() else {
        panic!("two currencies, two walks");
    };
    assert_eq!(brl.points, vec![d("0"), d("80"), d("80"), d("60")]);
    assert_eq!(brl.caption(), "REALIZED EQUITY · BRL");
    assert_eq!(usdt.points, vec![d("0"), d("0"), d("60"), d("60")]);
    assert_eq!(usdt.caption(), "REALIZED EQUITY · USDT");
    assert_eq!(
        walks.text(2),
        "+60.00 USDT",
        "a cell reads its own trade's walk"
    );
    assert_eq!(walks.text(3), "+60.00 BRL");
    assert_eq!(walks.value(3), d("60"));
    assert_eq!(walks.ends_text(), "+60.00 BRL / +60.00 USDT");
}

/// Money asked of a trade nobody priced: the priced trades keep their
/// money curve, the unpriced instrument walks its points, named, and says
/// why.
#[test]
fn an_unpriced_instrument_walks_its_points_beside_the_money() {
    let rows = vec![
        row("WINZ26", 1_000, "400", "2"),
        row("XYZ", 2_000, "-500", "1"),
    ];
    let walks = walks_of(&rows, &World::new(Some(PnlPrimary::Money)));
    let [brl, xyz] = walks.walks() else {
        panic!("money and one unpriced instrument, two walks");
    };
    assert_eq!(brl.points.last(), Some(&d("80")));
    assert_eq!(xyz.points, vec![d("0"), d("0"), d("-500")]);
    assert_eq!(
        xyz.caption(),
        "REALIZED EQUITY · XYZ · pts (pt value unset)"
    );
    assert_eq!(walks.ends_text(), "+80.00 BRL / -500 pts XYZ");
}

/// Points chosen outright still never sum across instruments: index
/// points and tether moves each get their own named curve.
#[test]
fn a_walk_in_chosen_points_plots_one_curve_per_instrument() {
    let rows = vec![
        row("WINZ26", 1_000, "400", "2"),
        row("BTCUSDT", 2_000, "60", "0.5"),
    ];
    for (chosen, win) in [
        (PnlPrimary::PointsTimesQty, "+400 pts WIN*"),
        (PnlPrimary::PointsPerContract, "+200 pts/ct WIN*"),
    ] {
        let walks = walks_of(&rows, &World::new(Some(chosen)));
        assert_eq!(walks.walks().len(), 2, "{chosen:?}");
        assert!(walks.walks().iter().all(|walk| walk.fallback.is_none()));
        assert!(
            walks.ends_text().starts_with(&format!("{win} / ")),
            "{chosen:?}: {}",
            walks.ends_text()
        );
    }
}

#[test]
fn the_bare_walk_stays_in_stored_points() {
    let walk = EquityWalk::of(&win_rows());
    assert_eq!(walk.points, vec![d("0"), d("400"), d("300"), d("350")]);
    assert_eq!(walk.unit, "pts");
    assert_eq!(walk.drawdown, Some((1, 2, d("100"))));
    let flat = EquityWalk::of(&[]);
    assert_eq!(flat.drawdown, None, "no trades, no drawdown");
    assert_eq!(flat.text(0), "0 pts");
}

#[test]
fn a_worded_view_leads_each_row_and_the_net_with_the_chosen_figure() {
    let history = LoadedHistory {
        rows: win_rows(),
        files: 1,
        unreadable_files: 0,
        problem_rows: 0,
        sessions: BTreeMap::new(),
    };
    let utc = TzOffset::new(0);
    let cut = || {
        ReportView::cut(
            &history,
            ReportPeriod::All,
            SourceFilter::All,
            &Default::default(),
            utc,
        )
    };
    assert_eq!(cut().trade_text(0), "", "a bare cut words nothing");

    let world = World::new(None);
    let view = cut().with_pnl(world.reader());
    assert_eq!(view.trade_text(0), "+80.00 BRL · +200 pts × 2");
    assert_eq!(
        view.trade_text(9),
        "",
        "past the end reads empty, never panics"
    );
    assert_eq!(
        view.net_text,
        ("+70.00 BRL".to_owned(), "+150 pts/ct".to_owned())
    );
    assert_eq!(view.equity.walks()[0].unit, "BRL");
    assert!(view.worded_by(world.reader()));

    let grouped = World::new(Some(PnlPrimary::PointsTimesQty));
    assert!(
        !view.worded_by(grouped.reader()),
        "a mode switch makes the cached wording stale"
    );
    let mut declared = World::new(None);
    declared.declared.insert(
        "WINZ26".to_owned(),
        quantick_trading::InstrumentMoney {
            point_value: d("1"),
            size_step: d("1"),
            min_size: d("1"),
            max_size: None,
            currency: quantick_trading::Currency::new("BRL").expect("BRL"),
            source: quantick_trading::MoneySource::Declared,
        },
    );
    assert!(
        !view.worded_by(declared.reader()),
        "so does a point value the trader declares"
    );
    let view = cut().with_pnl(grouped.reader());
    assert_eq!(view.trade_text(0), "+400 pts · +80.00 BRL");
    assert_eq!(view.equity.text(3), "+350 pts");
}

#[test]
fn saved_totals_are_summed_again_when_the_money_changes() {
    let rows = vec![row("WINZ26", 1_000, "400", "2")];
    let world = World::new(None);
    let mut totals = LedgerTotals::of_rows(world.reader(), &rows);
    let eighty = BTreeMap::from([(
        quantick_trading::Currency::new("BRL").expect("BRL"),
        d("80"),
    )]);
    assert_eq!(totals.net.money(), Some(&eighty));
    totals.reworded(world.reader(), Some(&rows));
    assert_eq!(totals.net.money(), Some(&eighty), "same reader, same sum");

    let mut declared = World::new(None);
    declared.declared.insert(
        "WINZ26".to_owned(),
        quantick_trading::InstrumentMoney {
            point_value: d("1"),
            size_step: d("1"),
            min_size: d("1"),
            max_size: None,
            currency: quantick_trading::Currency::new("BRL").expect("BRL"),
            source: quantick_trading::MoneySource::Declared,
        },
    );
    totals.reworded(declared.reader(), Some(&rows));
    let four_hundred = BTreeMap::from([(
        quantick_trading::Currency::new("BRL").expect("BRL"),
        d("400"),
    )]);
    assert_eq!(
        totals.net.money(),
        Some(&four_hundred),
        "a declared point value re-sums the saved half"
    );
}

/// The simulator's and the broker's trades of one market add up, in money
/// and in points alike: one curve, one net.
#[test]
fn sim_and_broker_trades_of_one_market_share_one_walk() {
    let mut rows = win_rows();
    rows[1].source = Some(history::SessionSource::Broker(
        quantick_trading::TradeMode::Real,
    ));
    rows[2].source = Some(history::SessionSource::Live);
    for (primary, end) in [
        (PnlPrimary::Money, "+70.00 BRL"),
        (PnlPrimary::PointsTimesQty, "+350 pts"),
    ] {
        let walks = walks_of(&rows, &World::new(Some(primary)));
        assert_eq!(walks.walks().len(), 1, "{primary:?}");
        assert_eq!(walks.ends_text(), end);
    }
}

/// Units that never add up: the NET tile leads with each walk's end, the
/// other figure behind it, coloured only where every end agrees.
#[test]
fn a_view_over_units_that_never_add_up_leads_with_each_end() {
    let history = LoadedHistory {
        rows: vec![
            row("WINZ26", 1_000, "400", "2"),
            row("BTCUSDT", 2_000, "-60", "0.5"),
        ],
        files: 1,
        unreadable_files: 0,
        problem_rows: 0,
        sessions: BTreeMap::new(),
    };
    let cut = || {
        ReportView::cut(
            &history,
            ReportPeriod::All,
            SourceFilter::All,
            &Default::default(),
            TzOffset::new(0),
        )
    };
    let money = cut().with_pnl(World::new(Some(PnlPrimary::Money)).reader());
    assert_eq!(money.net_text.0, "+80.00 BRL / -60.00 USDT");
    assert_eq!(
        money.net_tint,
        Decimal::ZERO,
        "a gain and a loss: no colour"
    );
    let points = World::new(Some(PnlPrimary::PointsTimesQty));
    let view = cut().with_pnl(points.reader());
    assert!(view.net_text.0.starts_with("+400 pts WIN* / "));
    assert_eq!(
        view.net_text.1, "+80.00 BRL / -60.00 USDT",
        "money behind the points"
    );
}

#[test]
fn a_trade_row_reads_as_eleven_inked_cells_and_its_hover_repeats_them() {
    let mut rows = win_rows();
    rows[0].trade.exit_reason = quantick_trading::ExitReason::TakeProfit;
    rows[0].source = Some(history::SessionSource::Broker(
        quantick_trading::TradeMode::Demo,
    ));
    rows[1].source = Some(history::SessionSource::Live);
    rows[2].source = Some(history::SessionSource::Replay);
    rows.push(row("WINZ26", 4_000, "0", "1"));
    let history = LoadedHistory {
        rows,
        files: 1,
        unreadable_files: 0,
        problem_rows: 0,
        sessions: BTreeMap::new(),
    };
    let world = World::new(None);
    let view = ReportView::cut(
        &history,
        ReportPeriod::All,
        SourceFilter::All,
        &Default::default(),
        TzOffset::new(-180),
    )
    .with_pnl(world.reader());

    let cells = view.trade_cells(0);
    let expected = [
        ("1", "", CellInk::Faint),
        ("1969-12-31", "", CellInk::Primary),
        ("21:00:01", "", CellInk::Muted),
        ("WINZ26", "", CellInk::Primary),
        ("LONG 2", "", CellInk::Side(Side::Buy)),
        ("100 → 100", "", CellInk::Muted),
        ("00:00", "", CellInk::Muted),
        ("take profit", "", CellInk::Muted),
        ("+80.00 BRL", "+200 pts × 2", CellInk::Outcome(d("400"))),
        ("+80.00 BRL", "", CellInk::Outcome(d("80"))),
        ("Broker DEMO", "", CellInk::Warn),
    ];
    for (column, (cell, (want_text, want_sub, want_ink))) in cells.iter().zip(expected).enumerate()
    {
        assert_eq!(
            (cell.text.as_str(), cell.sub.as_str(), cell.ink),
            (want_text, want_sub, want_ink),
            "column {column}"
        );
    }
    assert_eq!(
        view.trade_hover(0),
        "#1 · LONG 2 · 100 to 100 · +80.00 BRL · +200 pts × 2 · take profit · held 00:00 · Broker DEMO"
    );
    for (ordinal, (source, ink)) in [
        (1, ("Sim live", CellInk::Faint)),
        (2, ("Sim replay", CellInk::Warn)),
        (3, ("Sim (feed unknown)", CellInk::Faint)),
    ] {
        let [.., last] = view.trade_cells(ordinal);
        assert_eq!(
            (last.text.as_str(), last.ink),
            (source, ink),
            "row {ordinal}"
        );
    }
}

/// A short left in two exits is one trade to the strip and the calendar, on
/// the day of its last exit; the same opening time under another symbol is
/// another trade.
#[test]
fn partial_exits_are_one_trade_to_the_strip_and_the_calendar() {
    let day = 86_400_000_i64;
    let exit = |symbol: &str, closed_ms: i64, pnl_points: &str, quantity: &str| {
        let mut row = row(symbol, closed_ms, pnl_points, quantity);
        row.trade.opened_ms = 1_000;
        row
    };
    let rows = vec![
        exit("WINZ26", 2_000, "300", "2"),
        exit("WINZ26", day + 3_000, "-100", "1"),
        exit("WDOZ26", 4_000, "5", "1"),
    ];
    let world = World::new(Some(PnlPrimary::PointsPerContract));
    let totals = LedgerTotals::of_rows(world.reader(), &rows[..2]);
    assert_eq!((totals.trades, totals.wins), (1, 1));
    let positions = crate::report::positions::of_rows(&rows);
    assert_eq!(positions.len(), 2);
    let utc = quantick_engine::civil::TzOffset::new(0);
    let index = crate::report::calendar::DayIndex::build(
        rows.iter()
            .map(|row| (crate::report::positions::journal_of(row), &row.trade)),
        utc,
    );
    let day_of = |ms| quantick_engine::civil::CivilDate::from_ms(ms, utc);
    assert_eq!(
        index.stat(day_of(day + 3_000)).map(|stat| stat.trades),
        Some(1)
    );
    assert_eq!(index.stat(day_of(2_000)).map(|stat| stat.trades), Some(1));
}

/// A position tagged on one exit is kept whole by a filter, never split.
#[test]
fn a_filter_keeps_every_exit_of_a_position_it_admits_one_of() {
    let exit = |closed_ms: i64| {
        let mut row = row("WINZ26", closed_ms, "5", "1");
        row.trade.opened_ms = 500;
        row
    };
    let mut rows = vec![exit(1_000), exit(2_000), row("WINZ26", 3_000, "5", "1")];
    rows[0].tags = vec!["msc".to_owned()];
    let kept = crate::report::positions::admitted(&rows, |_| true, |row| !row.tags.is_empty());
    let closed: Vec<i64> = kept.iter().map(|row| row.trade.closed_ms).collect();
    assert_eq!(closed, [1_000, 2_000]);
}

/// The walk's drawdown, pinned over its tie rules, an all-losing run and an
/// empty one, in money and in points.
#[test]
fn the_walk_drawdown_holds_its_ties_in_money_and_points() {
    type Case = (&'static [i64], Option<(usize, usize, i64)>);
    let cases: [Case; 5] = [
        (&[10, -5, 5, -5], Some((1, 2, 5))),
        (&[10, -5, 5, -6], Some((1, 4, 6))),
        (&[-3, -4], Some((0, 2, 7))),
        (&[5, 0, 5], None),
        (&[], None),
    ];
    for primary in [PnlPrimary::Money, PnlPrimary::PointsTimesQty] {
        for (values, drawdown) in cases {
            let values = values.iter().map(|&value| Decimal::from(value));
            let walk = EquityWalk::walk(values, primary, "u".to_owned());
            let drawdown = drawdown.map(|(peak, trough, depth)| (peak, trough, depth.into()));
            assert_eq!(walk.drawdown, drawdown, "{primary:?} {:?}", walk.points);
        }
    }
}

/// The strip under the ledger and the headline tile read one win rate:
/// two of three is 67% on both, and a midpoint (1 of 8) rounds alike.
#[test]
fn the_ledger_strip_rounds_the_win_rate_as_the_headline_tile_does() {
    let theme = ResolvedTheme::parse(quantick_appearance::LIGHT).expect("a bundled theme");
    let one_in_eight = (0..8)
        .map(|at| {
            row(
                "WINZ26",
                at * 1_000 + 1,
                if at == 0 { "5" } else { "-1" },
                "1",
            )
        })
        .collect();
    for (rows, shown) in [(win_rows(), "67%"), (one_in_eight, "12%")] {
        let history = LoadedHistory {
            rows,
            files: 1,
            unreadable_files: 0,
            problem_rows: 0,
            sessions: BTreeMap::new(),
        };
        let view = ReportView::cut(
            &history,
            ReportPeriod::All,
            SourceFilter::All,
            &Default::default(),
            TzOffset::new(0),
        );
        let strip = LedgerTotals::of_rows(PnlReader::plain(), &history.rows).summary(false, 0);
        assert!(strip.ends_with(&format!(" · {shown} win")), "{strip}");
        assert_eq!(tiles(&view, &theme)[1].value, shown);
    }
}
