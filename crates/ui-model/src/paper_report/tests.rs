//! Eight real-data tests transferred from ui-egui/src/paper_report/tests/mod.rs at
//! 1d9fa33fc4db5fead8499593e80b8ca7255f8dda. Fixtures and assertions are retained;
//! only the account fixture is replaced by the headless report owner. Native,
//! filesystem, focus, scroll and host tests remain in app. Support is counted here.
use super::*;
use crate::Model as _;
use quantick_engine::Side;
use quantick_paper::report::HistoryRow;
use quantick_paper::report::snapshot::ReportWindow;
use quantick_sim::history;
use quantick_trading::ClosedTrade;
use rust_decimal::Decimal;

mod date_context;
mod merge_controls;
mod source_selection;

#[test]
fn scoped_open_replaces_stale_filters_and_reloads_keep_the_exact_session() {
    let tz = TzOffset::new(-180);
    let day = quantick_engine::civil::parse_iso_date("2026-11-18").unwrap();
    let key = SessionKey::parse("broker/WINZ26/20261118-124104.csv").unwrap();
    let mut rows = vec![
        row(
            "WINZ26",
            Some(history::SessionSource::Broker(
                quantick_trading::TradeMode::Demo,
            )),
            trade_at(day.start_ms(tz) + 1, 5),
        ),
        row(
            "X",
            Some(history::SessionSource::Replay),
            trade_at(day.start_ms(tz) + 2, 100),
        ),
    ];
    rows[0].session = Some(key.clone());
    rows[1].session = Some(SessionKey::parse("X/other.csv").unwrap());
    let mut state = State::default();
    Model::update(
        &mut state,
        Intent::Symbols(BTreeSet::from(["X".to_owned()])),
    );
    Model::update(&mut state, Intent::Source(SourceFilter::Replay.into()));
    Model::update(&mut state, Intent::Days(DaySet::single(day.offset_days(1))));
    let scoped = |rows| {
        Intent::Scoped(Box::new(PreparedReport {
            receipt: ReportReceipt {
                request: ReportRequest::Session {
                    session: key.clone(),
                    day: None,
                },
                title: "Broker · Opening".to_owned(),
                trades: 1,
                net_points: Decimal::from(5),
            },
            history: history_rows(rows),
            symbols: vec!["WINZ26".to_owned(), "X".to_owned()],
            rates: Default::default(),
        }))
    };
    Model::update(&mut state, scoped(rows.clone()));
    state.ensure_report_view(tz, PnlReader::plain());
    assert!(state.report_open());
    assert!(state.report_symbol().is_none());
    assert!(state.picked_days().is_empty());
    assert_eq!(state.snapshot().unwrap().rows.len(), 1);
    assert_eq!(
        state.snapshot().unwrap().report.net_points,
        Decimal::from(5)
    );
    assert_eq!(
        Model::update(&mut state, Intent::JournalChanged).load,
        Some(Load::Report(BTreeSet::new()))
    );
    rows[0].trade.pnl_points = Decimal::from(7);
    Model::update(&mut state, loaded_report(rows.clone()));
    state.ensure_report_view(tz, PnlReader::plain());
    assert_eq!(state.snapshot().unwrap().rows.len(), 1);
    assert_eq!(
        state.snapshot().unwrap().report.net_points,
        Decimal::from(7)
    );
    for reopen in [false, true] {
        Model::update(&mut state, scoped(rows.clone()));
        state.ensure_report_view(tz, PnlReader::plain());
        assert_eq!(state.snapshot().unwrap().rows.len(), 1);
        let symbol = "WINZ26".to_owned();
        let intent = if reopen {
            Model::update(&mut state, Intent::Close);
            Intent::Open(symbol.clone())
        } else {
            Intent::ClearFilters(symbol.clone())
        };
        assert_eq!(
            Model::update(&mut state, intent).load,
            Some(Load::Report(BTreeSet::from([symbol])))
        );
        assert!(state.report_open());
        assert!(state.report_scope().is_none());
        assert_eq!(state.report_source(), SourceFilter::Real.into());
    }
}

#[test]
fn both_ledger_gesture_paths_request_the_same_scoped_load_and_closes_refresh_the_ledger() {
    let request = ReportRequest::Session {
        session: SessionKey::parse("WINZ26/a.csv").unwrap(),
        day: Some(quantick_engine::civil::parse_iso_date("2026-11-18").unwrap()),
    };
    let tz = TzOffset::new(-180);
    let mut state = State::default();
    Model::update(&mut state, Intent::Ledger(LedgerIntent::Timezone(tz)));
    for intent in [
        LedgerIntent::Session(SessionPress::Report(request.clone())),
        LedgerIntent::Rows(Box::new(RowInput {
            session: Some(SessionPress::Report(request.clone())),
            ..Default::default()
        })),
    ] {
        assert_eq!(
            Model::update(&mut state, Intent::Ledger(intent)).load,
            Some(Load::Scoped(request.clone(), tz))
        );
    }
    Model::update(&mut state, loaded_ledger(vec![]));
    assert!(
        Model::update(&mut state, Intent::JournalChanged)
            .load
            .is_none(),
        "a closed report does no IO"
    );
    assert_eq!(
        Model::update(&mut state, Intent::Ledger(LedgerIntent::EnsureLoaded)).load,
        Some(Load::Ledger(LedgerScope::Chart))
    );
}

#[test]
fn delivered_effects_keep_import_and_latest_present_outputs_after_local_loads() {
    let mut output = Effects::default();
    output.append_delivered(Effects {
        load: Some(Load::Report(BTreeSet::new())),
        start_import: true,
        toast: Some("first".to_owned()),
        ledger: Some(LedgerAction::OpenTicket),
        pnl_pick: Some(quantick_paper::pnl::PnlPick::Primary(
            quantick_paper::pnl::PnlPrimary::Money,
        )),
    });
    output.append_delivered(Effects::default());
    assert_eq!(
        output,
        Effects {
            start_import: true,
            toast: Some("first".to_owned()),
            ledger: Some(LedgerAction::OpenTicket),
            pnl_pick: Some(quantick_paper::pnl::PnlPick::Primary(
                quantick_paper::pnl::PnlPrimary::Money
            )),
            ..Default::default()
        }
    );
    output.append_delivered(Effects {
        toast: Some("latest".to_owned()),
        ledger: Some(LedgerAction::Navigate(10, 20)),
        ..Default::default()
    });
    assert_eq!(
        output,
        Effects {
            start_import: true,
            toast: Some("latest".to_owned()),
            ledger: Some(LedgerAction::Navigate(10, 20)),
            pnl_pick: Some(quantick_paper::pnl::PnlPick::Primary(
                quantick_paper::pnl::PnlPrimary::Money
            )),
            ..Default::default()
        }
    );
}

// Fixture-compatible access keeps every transferred assertion and actual domain
// datum intact. Only projection installation and actions call Model::update.
struct ReportFixture(State);
impl ReportFixture {
    fn new() -> Self {
        Self(State::default())
    }
    fn report_state(&self) -> &State {
        &self.0
    }
    fn report_state_mut(&mut self) -> &mut State {
        &mut self.0
    }
    fn report_parts(&mut self) -> (&mut State, LiveCloses<'static>) {
        (&mut self.0, LiveCloses::default())
    }
}
impl State {
    fn ensure_report_view(&mut self, tz: TzOffset, pnl: PnlReader<'_>) {
        if let Some(receipt) = self.project_report(tz, pnl) {
            Model::update(self, Intent::InstallReport(receipt));
        }
    }
    fn pick_report_day(&mut self, day: CivilDate, extend: bool) {
        Model::update(self, Intent::PickDay { day, extend });
    }
    fn set_day_collapsed(&mut self, day: CivilDate, folded: bool) {
        Model::update(self, Intent::Ledger(LedgerIntent::FoldDay(day, folded)));
    }
    fn toggle_all_days(&mut self, expand: bool, live: &LiveCloses<'_>) {
        let receipt = self.project_day_folds(expand, *live);
        Model::update(self, Intent::Ledger(LedgerIntent::FoldDays(receipt)));
    }
}

/// A closed trade that netted `pnl` points, closing at `closed_ms`.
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

fn row(symbol: &str, source: Option<history::SessionSource>, trade: ClosedTrade) -> HistoryRow {
    HistoryRow {
        symbol: symbol.to_owned(),
        source,
        trade_ref: history::TradeRefs::default().next(&trade),
        trade,
        session: None,
        tags: Vec::new(),
    }
}

/// The ledger lists the chart's instrument, one the trader names, or
/// all of them — and the picker's label always says which.

#[test]
fn the_report_opens_on_real_and_keeps_replay_out_until_asked() {
    let utc = TzOffset::new(0);
    let day = 86_400_000_i64;
    let mut paper = ReportFixture::new();
    assert_eq!(
        paper.report_state().report_source(),
        SourceFilter::Real.into(),
        "practice runs never inflate the real track record unasked"
    );
    paper.report_state_mut().report = Some(LoadedHistory {
        rows: vec![
            row("X", Some(history::SessionSource::Live), trade_at(day, 5)),
            row("X", None, trade_at(2 * day, 3)),
            row(
                "X",
                Some(history::SessionSource::Replay),
                trade_at(3 * day, 100),
            ),
        ],
        files: 3,
        unreadable_files: 0,
        problem_rows: 0,
        sessions: Default::default(),
    });
    paper
        .report_state_mut()
        .ensure_report_view(utc, PnlReader::plain());
    let view = paper
        .report_state()
        .report_view
        .as_ref()
        .expect("view built");
    assert_eq!(view.rows.len(), 2, "live + unrecorded-legacy count as real");
    assert_eq!(
        view.hidden_by_source_or_scope, 1,
        "the replay trade sits behind the filter"
    );
    assert_eq!(
        view.anchor_ms,
        Some(2 * day),
        "the anchor comes from the filtered scope, not the replay trade"
    );
    assert_eq!(view.report.net_points, Decimal::from(8));

    Model::update(
        paper.report_state_mut(),
        Intent::Source(SourceFilter::Replay.into()),
    );
    paper
        .report_state_mut()
        .ensure_report_view(utc, PnlReader::plain());
    let view = paper.report_state().report_view.as_ref().expect("rebuilt");
    assert_eq!(view.rows.len(), 1, "the practice run, alone");
    assert_eq!(view.report.net_points, Decimal::from(100));
    assert_eq!(view.hidden_by_source_or_scope, 2);

    Model::update(
        paper.report_state_mut(),
        Intent::Source(SourceFilter::All.into()),
    );
    paper
        .report_state_mut()
        .ensure_report_view(utc, PnlReader::plain());
    let view = paper.report_state().report_view.as_ref().expect("rebuilt");
    assert_eq!(view.rows.len(), 3, "All mixes on purpose");
    assert_eq!(view.hidden_by_source_or_scope, 0);
}

/// The report answers as data, not only as pixels: the snapshot names
/// the window in force and hands back the very rows the tiles, the
/// curve and the list were computed from. An operator that cannot see
/// the screen reads this.
#[test]
fn the_report_reports_itself_as_data() {
    let tz = TzOffset::new(-180);
    let day = CivilDate::from_ymd(2026, 8, 17);
    let mut paper = ReportFixture::new();
    assert!(
        paper.report_state().snapshot().is_none(),
        "nothing loaded, nothing to report"
    );
    paper.report_state_mut().report = Some(LoadedHistory {
        rows: vec![
            row("WINV26", None, trade_at(day.start_ms(tz) + 60_000, 5)),
            row(
                "WINV26",
                Some(history::SessionSource::Replay),
                trade_at(day.start_ms(tz) + 120_000, 9),
            ),
            row(
                "WINV26",
                None,
                trade_at(day.offset_days(1).start_ms(tz) + 60_000, -3),
            ),
        ],
        files: 1,
        unreadable_files: 0,
        problem_rows: 0,
        sessions: Default::default(),
    });
    Model::update(
        paper.report_state_mut(),
        Intent::Symbols(BTreeSet::from(["WINV26".to_owned()])),
    );

    // The pills in force, no dates picked.
    paper.report_state_mut().filter.period = ReportPeriod::All;
    paper
        .report_state_mut()
        .ensure_report_view(tz, PnlReader::plain());
    let snapshot = paper.report_state().snapshot().expect("a snapshot");
    assert_eq!(snapshot.symbol, Some("WINV26"));
    assert_eq!(snapshot.source, SourceFilter::Real.into());
    assert_eq!(snapshot.window, ReportWindow::Period(ReportPeriod::All));
    assert_eq!(snapshot.rows.len(), 2, "the practice run is filtered out");
    assert_eq!(snapshot.hidden_by_source_or_scope, 1);
    assert_eq!(snapshot.report.net_points, Decimal::from(2));
    assert_eq!(snapshot.window.label(), "everything saved");

    // The named action a script would call, then the same read-back.
    paper.report_state_mut().pick_report_day(day, false);
    paper
        .report_state_mut()
        .ensure_report_view(tz, PnlReader::plain());
    let snapshot = paper.report_state().snapshot().expect("a snapshot");
    assert_eq!(
        snapshot.window,
        ReportWindow::Dates(DaySet::single(day)),
        "a range and a period are never both in force"
    );
    assert_eq!(snapshot.rows.len(), 1);
    assert_eq!(snapshot.rows[0].symbol, "WINV26");
    assert_eq!(snapshot.hidden_outside, 1, "the next day sits outside");
    assert_eq!(
        snapshot.window.label(),
        "Aug 17 · 1 day",
        "and it names itself"
    );
    // The numbers the tiles show come from the very rows handed back.
    let net: Decimal = snapshot
        .rows
        .iter()
        .map(|row| row.trade.pnl_points)
        .sum::<Decimal>();
    assert_eq!(snapshot.report.net_points, net);
}

/// Folding is per civil day and reversible, and the "fold everything"
/// control reports honestly whether it has anything left to fold.
#[test]
fn days_fold_shut_one_at_a_time_or_all_at_once() {
    let tz = TzOffset::new(-180);
    let day = CivilDate::from_ymd(2026, 8, 17);
    let mut paper = ReportFixture::new();
    paper.report_state_mut().ledger_tz = tz;
    paper.report_state_mut().history_cache = Some(LoadedHistory {
        rows: vec![
            row("X", None, trade_at(day.start_ms(tz) + 60_000, 5)),
            row("X", None, trade_at(day.end_ms(tz) - 1, -2)),
            row("X", None, trade_at(day.offset_days(1).start_ms(tz), 7)),
        ],
        files: 1,
        unreadable_files: 0,
        problem_rows: 0,
        sessions: Default::default(),
    });
    assert!(
        !{
            let (state, env) = paper.report_parts();
            state.all_days_collapsed(env)
        },
        "nothing is folded to begin with"
    );

    paper.report_state_mut().set_day_collapsed(day, true);
    assert!(
        paper
            .report_state()
            .collapsed_days
            .contains(&day.day_number())
    );
    assert!(
        !{
            let (state, env) = paper.report_parts();
            state.all_days_collapsed(env)
        },
        "the next day is still open, so the control still offers to fold"
    );

    {
        let (state, env) = paper.report_parts();
        state.toggle_all_days(false, &env)
    };
    assert!(
        {
            let (state, env) = paper.report_parts();
            state.all_days_collapsed(env)
        },
        "both days shut"
    );
    assert_eq!(paper.report_state().collapsed_days.len(), 2);

    {
        let (state, env) = paper.report_parts();
        state.toggle_all_days(true, &env)
    };
    assert!(paper.report_state().collapsed_days.is_empty());
    assert!(!{
        let (state, env) = paper.report_parts();
        state.all_days_collapsed(env)
    });

    // An empty ledger has nothing folded *and* nothing to fold: the
    // control must not claim everything is already shut.
    let mut empty = ReportFixture::new();
    assert!(!{
        let (state, env) = empty.report_parts();
        state.all_days_collapsed(env)
    });
}

/// A picked day cuts the report to that civil day, and a picked span
/// to both its ends inclusive. The pills stand down while it holds, so
/// a chosen date can never come back empty because a forgotten pill
/// was cutting too.
#[test]
fn a_picked_calendar_range_cuts_the_report_and_the_pills_stand_down() {
    let tz = TzOffset::new(-180);
    let first = CivilDate::from_ymd(2026, 8, 12);
    let mut paper = ReportFixture::new();
    paper.report_state_mut().report = Some(LoadedHistory {
        rows: vec![
            row("X", None, trade_at(first.start_ms(tz) + 3_600_000, 5)),
            row(
                "X",
                None,
                trade_at(first.offset_days(3).start_ms(tz) + 60_000, -2),
            ),
            // The last millisecond of the 17th, local — inside a range
            // that ends on the 17th.
            row("X", None, trade_at(first.offset_days(5).end_ms(tz) - 1, 7)),
            row("X", None, trade_at(first.offset_days(6).start_ms(tz), 11)),
        ],
        files: 1,
        unreadable_files: 0,
        problem_rows: 0,
        sessions: Default::default(),
    });
    // A pill that would hide the older trades is deliberately left on:
    // the range must win outright, not intersect.
    paper.report_state_mut().filter.period = ReportPeriod::Today;

    paper.report_state_mut().pick_report_day(first, false);
    paper
        .report_state_mut()
        .ensure_report_view(tz, PnlReader::plain());
    let view = paper.report_state().report_view.as_ref().expect("a view");
    assert_eq!(view.rows.len(), 1, "one day, one trade");
    assert_eq!(view.days.label(), "Aug 12 · 1 day");
    assert_eq!(view.hidden_outside, 3, "and it counts what it hides");
    assert_eq!(view.report.net_points, Decimal::from(5), "the tiles agree");

    // Shift+click the 17th: every day from the 12th through it.
    paper
        .report_state_mut()
        .pick_report_day(first.offset_days(5), true);
    paper
        .report_state_mut()
        .ensure_report_view(tz, PnlReader::plain());
    let view = paper.report_state().report_view.as_ref().expect("a view");
    assert_eq!(view.rows.len(), 3, "both ends of the span are inside");
    assert_eq!(view.days.label(), "Aug 12 to Aug 17 · 6 days");
    assert_eq!(view.hidden_outside, 1, "only the 18th sits outside");
    assert_eq!(view.report.net_points, Decimal::from(10));

    // Clearing hands the window back to the pills, unchanged.
    Model::update(paper.report_state_mut(), Intent::Days(DaySet::default()));
    paper.report_state_mut().filter.period = ReportPeriod::All;
    paper
        .report_state_mut()
        .ensure_report_view(tz, PnlReader::plain());
    let view = paper.report_state().report_view.as_ref().expect("a view");
    assert!(view.days.is_empty());
    assert_eq!(view.rows.len(), 4, "every saved trade is back");
    assert_eq!(view.hidden_outside, 0);
}

/// A day the trader picked that holds nothing is answered, not hidden:
/// the view is empty, the range still names itself, and every saved
/// trade is counted as sitting outside it.
#[test]
fn a_picked_day_with_no_trades_reports_an_honest_empty() {
    let tz = TzOffset::new(0);
    let day = CivilDate::from_ymd(2026, 8, 12);
    let mut paper = ReportFixture::new();
    paper.report_state_mut().report = Some(LoadedHistory {
        rows: vec![row("X", None, trade_at(day.offset_days(2).start_ms(tz), 5))],
        files: 1,
        unreadable_files: 0,
        problem_rows: 0,
        sessions: Default::default(),
    });
    paper.report_state_mut().pick_report_day(day, false);
    paper
        .report_state_mut()
        .ensure_report_view(tz, PnlReader::plain());
    let view = paper.report_state().report_view.as_ref().expect("a view");
    assert!(view.rows.is_empty());
    assert_eq!(view.days.label(), "Aug 12 · 1 day");
    assert_eq!(view.hidden_outside, 1, "the trade exists, just not here");
}

/// An empty report says why — the picked dates first, then the trades the
/// source or a scope holds back, else the period — and offers "Clear
/// filters" only while something narrows it past this symbol, all time.
#[test]
fn an_empty_report_names_why_and_offers_clear_only_when_narrowed() {
    let tz = TzOffset::new(0);
    let day = CivilDate::from_ymd(2026, 8, 12);
    let mut state = State::default();
    Model::update(
        &mut state,
        Intent::Symbols(BTreeSet::from(["X".to_owned()])),
    );
    Model::update(&mut state, Intent::Period(ReportPeriod::All));
    assert!(
        !state.filters_narrowed("X"),
        "this symbol, all time, no dates"
    );
    assert!(state.filters_narrowed("Y"), "another symbol narrows it");
    assert_eq!(
        state.empty_hint(),
        "X has no trades in everything saved. Try \"All\", or another symbol."
    );
    let replay = Some(history::SessionSource::Replay);
    let rows = vec![row("X", replay, trade_at(day.start_ms(tz) + 1, 5))];
    Model::update(&mut state, loaded_report(rows));
    state.ensure_report_view(tz, PnlReader::plain());
    assert_eq!(
        state.empty_hint(),
        "X has 1 trade(s) outside the selected source or report scope."
    );
    Model::update(&mut state, Intent::Days(DaySet::single(day)));
    assert!(state.filters_narrowed("X"), "picked dates narrow it");
    assert_eq!(
        state.empty_hint(),
        "X closed no trades on Aug 12 · 1 day - pick other days, or clear the \
         dates to go back to the period pills."
    );
    let mut unread = history_rows(Vec::new());
    unread.unreadable_files = 1;
    state.report = Some(unread);
    assert!(
        state.empty_hint().ends_with("trades may be missing."),
        "{}",
        state.empty_hint()
    );
}

/// The calendar highlights days from the same trades the report would
/// show — after the Source filter, on the display timezone's clock.
#[test]
fn the_day_index_follows_the_source_filter_and_the_timezone() {
    let tz = TzOffset::new(-180);
    let day = CivilDate::from_ymd(2026, 8, 17);
    let mut paper = ReportFixture::new();
    paper.report_state_mut().report = Some(LoadedHistory {
        rows: vec![
            row(
                "X",
                Some(history::SessionSource::Live),
                trade_at(day.start_ms(tz) + 60_000, 5),
            ),
            row(
                "X",
                Some(history::SessionSource::Replay),
                trade_at(day.offset_days(1).start_ms(tz) + 60_000, 9),
            ),
        ],
        files: 1,
        unreadable_files: 0,
        problem_rows: 0,
        sessions: Default::default(),
    });
    paper
        .report_state_mut()
        .ensure_report_view(tz, PnlReader::plain());
    assert_eq!(
        paper.report_state().report_days.len(),
        1,
        "Real hides the practice day"
    );
    assert!(paper.report_state().report_days.stat(day).is_some());
    assert!(
        paper
            .report_state()
            .report_days
            .stat(day.offset_days(1))
            .is_none()
    );

    Model::update(
        paper.report_state_mut(),
        Intent::Source(SourceFilter::All.into()),
    );
    paper
        .report_state_mut()
        .ensure_report_view(tz, PnlReader::plain());
    assert_eq!(
        paper.report_state().report_days.len(),
        2,
        "Both lights up both days"
    );

    // The same trades, read on another clock, land on other days.
    paper
        .report_state_mut()
        .ensure_report_view(TzOffset::new(0), PnlReader::plain());
    assert_eq!(paper.report_state().report_days.len(), 2);
    assert!(
        paper
            .report_state()
            .report_days
            .stat(CivilDate::from_ymd(2026, 8, 17))
            .is_some(),
        "03:01 UTC on the 17th is still the 17th in UTC"
    );
}

#[test]
fn the_report_view_filters_by_period_from_the_newest_trade() {
    let utc = TzOffset::new(0);
    let day = 86_400_000_i64;
    let mut paper = ReportFixture::new();
    paper.report_state_mut().report = Some(LoadedHistory {
        rows: vec![
            row("X", None, trade_at(10 * day, 5)),
            row("X", None, trade_at(18 * day, -2)),
            row("X", None, trade_at(20 * day + 3_600_000, 7)),
        ],
        files: 1,
        unreadable_files: 0,
        problem_rows: 0,
        sessions: Default::default(),
    });
    paper.report_state_mut().filter.period = ReportPeriod::Week;
    paper
        .report_state_mut()
        .ensure_report_view(utc, PnlReader::plain());
    let view = paper
        .report_state()
        .report_view
        .as_ref()
        .expect("view built");
    assert_eq!(
        view.anchor_ms,
        Some(20 * day + 3_600_000),
        "anchored to the newest saved trade, not a clock"
    );
    assert_eq!(view.rows.len(), 2, "the 10-day-old trade is outside 7d");
    assert_eq!(view.hidden_outside, 1, "and the view counts what it hides");
    assert_eq!(view.report.net_points, Decimal::from(5));

    paper.report_state_mut().filter.period = ReportPeriod::All;
    paper
        .report_state_mut()
        .ensure_report_view(utc, PnlReader::plain());
    assert_eq!(
        paper
            .report_state()
            .report_view
            .as_ref()
            .expect("rebuilt")
            .rows
            .len(),
        3,
        "All sees everything again"
    );
}

#[test]
fn all_symbols_hides_older_markets_but_says_so_and_scope_restores_them() {
    let utc = TzOffset::new(0);
    let day = 86_400_000_i64;
    let mut paper = ReportFixture::new();
    paper.report_state_mut().report = Some(LoadedHistory {
        rows: vec![
            row("OLDSYM", None, trade_at(day, 5)),
            row("NEWSYM", None, trade_at(60 * day, 7)),
        ],
        files: 2,
        unreadable_files: 0,
        problem_rows: 0,
        sessions: Default::default(),
    });
    paper.report_state_mut().filter.period = ReportPeriod::Month;
    paper
        .report_state_mut()
        .ensure_report_view(utc, PnlReader::plain());
    let view = paper
        .report_state()
        .report_view
        .as_ref()
        .expect("view built");
    assert_eq!(
        view.rows.len(),
        1,
        "30d back from the newest trade hides the older market entirely"
    );
    assert_eq!(view.hidden_outside, 1, "the support line can say so");

    // Narrowing the combo re-anchors on the old market's own newest
    // trade — the "my trades came back" behaviour, now spelled out.
    paper.report_state_mut().report = Some(LoadedHistory {
        rows: vec![row("OLDSYM", None, trade_at(day, 5))],
        files: 1,
        unreadable_files: 0,
        problem_rows: 0,
        sessions: Default::default(),
    });
    paper.report_state_mut().report_view = None;
    paper
        .report_state_mut()
        .ensure_report_view(utc, PnlReader::plain());
    let view = paper.report_state().report_view.as_ref().expect("rebuilt");
    assert_eq!(view.rows.len(), 1, "its own scope shows the old market");
    assert_eq!(view.hidden_outside, 0);
}

// New composition support: build the same real rows and move IO receipts once.
fn history_rows(rows: Vec<HistoryRow>) -> LoadedHistory {
    LoadedHistory {
        rows,
        files: 1,
        unreadable_files: 0,
        problem_rows: 0,
        sessions: Default::default(),
    }
}
fn loaded_report(rows: Vec<HistoryRow>) -> Intent {
    Intent::LoadedReport(LoadedReport {
        history: history_rows(rows),
        symbols: vec!["X".to_owned()],
        rates: Default::default(),
    })
}
fn loaded_ledger(rows: Vec<HistoryRow>) -> Intent {
    let history = history_rows(rows);
    Intent::LoadedLedger(LoadedLedger::new(
        history,
        vec!["X".to_owned()],
        PnlReader::plain(),
    ))
}

/// The picker lists journal folders, so the chart's own symbol is ticked
/// there and unticking it takes it out.
#[test]
fn a_chart_symbol_is_chosen_as_its_journal_folder() {
    let mut state = State::default();
    let chosen = |symbol: &str| Some(Load::Report(BTreeSet::from([symbol.to_owned()])));
    let opened = Model::update(&mut state, Intent::Open("EUR/USD".to_owned()));
    assert_eq!(opened.load, chosen("EUR_USD"));
    assert!(!state.filters_narrowed("EUR/USD"));
    let unticked = Model::update(&mut state, Intent::ToggleSymbol("EUR_USD".to_owned()));
    assert_eq!(unticked.load, Some(Load::Report(BTreeSet::new())));
}

#[test]
fn paper_report_filters_calendar_and_snapshot_keep_one_owner() {
    let tz = TzOffset::new(0);
    let day = CivilDate::from_ymd(2026, 8, 12);
    let mut adapter = crate::Adapter::<Model, (), Effects>::new((), std::convert::identity);
    let mut loaded = Some(loaded_report(vec![
        row("X", None, trade_at(day.start_ms(tz), 5)),
        row(
            "X",
            Some(history::SessionSource::Replay),
            trade_at(day.offset_days(1).start_ms(tz), 9),
        ),
    ]));
    let mut requests = 0;
    let mut emitted = Vec::new();
    adapter.with_updates(
        |effects| emitted.push(effects),
        |_, session| {
            session.with_local_effects(
                &mut |mut effects| {
                    let receipt = effects.load.take().map(|request| {
                        assert_eq!(request, Load::Report(BTreeSet::from(["X".to_owned()])));
                        requests += 1;
                        loaded.take().expect("one moved load")
                    });
                    (effects, receipt)
                },
                |session| {
                    session.update(Intent::Open("X".to_owned()));
                    assert_eq!(
                        session.state().report.as_ref().unwrap().rows.len(),
                        2,
                        "terminal receipt is synchronous"
                    );
                    let cut = session
                        .state()
                        .project_report(tz, PnlReader::plain())
                        .unwrap();
                    session.update(Intent::InstallReport(cut));
                    assert_eq!(session.state().snapshot().unwrap().rows.len(), 1);
                    session.update(Intent::Source(SourceFilter::All.into()));
                    session.update(Intent::Days(DaySet::single(day.offset_days(1))));
                    let cut = session
                        .state()
                        .project_report(tz, PnlReader::plain())
                        .unwrap();
                    session.update(Intent::InstallReport(cut));
                    let snapshot = session.state().snapshot().unwrap();
                    assert_eq!(snapshot.source, SourceFilter::All.into());
                    assert_eq!(
                        snapshot.window,
                        ReportWindow::Dates(DaySet::single(day.offset_days(1)))
                    );
                    assert_eq!(snapshot.report.net_points, Decimal::from(9));
                },
            );
        },
    );
    assert_eq!(requests, 1);
    assert!(loaded.is_none());
    assert!(
        emitted.iter().all(|effects| effects == &Effects::default()),
        "terminal receipt asks for no second IO"
    );
    assert!(adapter.model_state.report_open);
}

#[test]
fn paper_report_projection_receipts_preserve_freshness_and_month() {
    use quantick_paper::pnl::{PnlPrimary, PnlSettings};
    let tz = TzOffset::new(0);
    let january = CivilDate::from_ymd(2026, 1, 2);
    let august = CivilDate::from_ymd(2026, 8, 12);
    let mut state = State::default();
    Model::update(
        &mut state,
        loaded_report(vec![
            row("X", None, trade_at(january.start_ms(tz), 2)),
            row(
                "X",
                Some(history::SessionSource::Replay),
                trade_at(august.start_ms(tz), 9),
            ),
        ]),
    );
    let stale = state.project_report(tz, PnlReader::plain()).unwrap();
    Model::update(&mut state, Intent::Source(SourceFilter::Replay.into()));
    Model::update(&mut state, Intent::InstallReport(stale));
    assert!(
        state.report_view.is_none(),
        "an obsolete projection cannot restore a retired filter"
    );
    state.ensure_report_view(tz, PnlReader::plain());
    assert_eq!(state.calendar.month, Some(august.month_start()));
    assert_eq!(state.report_days.len(), 1);
    assert!(
        state.project_report(tz, PnlReader::plain()).is_none(),
        "warm frames borrow the cache"
    );
    Model::update(&mut state, Intent::ShowMonth(Some(january.month_start())));
    Model::update(&mut state, Intent::Days(DaySet::single(august)));
    state.ensure_report_view(tz, PnlReader::plain());
    assert_eq!(
        state.calendar.month,
        Some(january.month_start()),
        "range changes keep the day-index key and month"
    );
    let settings = PnlSettings {
        chosen: Some(PnlPrimary::PointsTimesQty),
        ..Default::default()
    };
    let pnl = PnlReader {
        book: PnlReader::plain().book,
        settings: &settings,
    };
    assert!(
        state.project_report(tz, pnl).is_some(),
        "actual borrowed money policy invalidates wording"
    );
    state.ensure_report_view(tz, pnl);
    assert!(state.report_view.as_ref().unwrap().worded_by(pnl));
    assert_eq!(
        state.calendar.month,
        Some(january.month_start()),
        "money alone does not reset the month"
    );
    state.ensure_report_view(TzOffset::new(-180), pnl);
    assert_eq!(
        state.calendar.month,
        Some(january.month_start()),
        "timezone changes preserve the month being browsed"
    );
    Model::update(
        &mut state,
        loaded_report(vec![row("X", None, trade_at(january.start_ms(tz), 3))]),
    );
    Model::update(&mut state, Intent::Source(SourceFilter::Real.into()));
    state.ensure_report_view(tz, pnl);
    assert_eq!(
        state.calendar.month,
        Some(january.month_start()),
        "new history preserves the month being browsed"
    );
}

#[test]
fn paper_report_lifecycle_requests_reload_only_at_existing_boundaries() {
    let mut state = State::default();
    Model::update(&mut state, Intent::Ledger(LedgerIntent::Pages(4)));
    for intent in [Intent::HistoryImported, Intent::DirectoryChanged] {
        assert_eq!(
            Model::update(&mut state, intent),
            Effects::default(),
            "closed reports do not read history"
        );
        assert_eq!(state.ledger_pages, 1);
    }
    assert_eq!(
        Model::update(&mut state, Intent::Open("X".to_owned())).load,
        Some(Load::Report(BTreeSet::from(["X".to_owned()])))
    );
    assert_eq!(
        Model::update(&mut state, loaded_report(vec![])),
        Effects::default()
    );
    Model::update(&mut state, Intent::Symbols(BTreeSet::new()));
    assert_eq!(
        Model::update(&mut state, Intent::Open("Y".to_owned())).load,
        Some(Load::Report(BTreeSet::new())),
        "later opens retain scope"
    );
    for intent in [
        Intent::JournalChanged,
        Intent::HistoryImported,
        Intent::JournalEdited,
        Intent::DirectoryChanged,
    ] {
        assert_eq!(
            Model::update(&mut state, intent).load,
            Some(Load::Report(BTreeSet::new()))
        );
    }
    Model::update(&mut state, Intent::Ledger(LedgerIntent::Pages(4)));
    Model::update(&mut state, Intent::SymbolChanged);
    assert_eq!(
        state.ledger_pages, 4,
        "per-frame symbol sync preserves pages"
    );
    assert_eq!(
        Model::update(&mut state, Intent::Ledger(LedgerIntent::EnsureLoaded)).load,
        Some(Load::Ledger(LedgerScope::Chart))
    );
    Model::update(&mut state, loaded_ledger(vec![]));
    assert_eq!(state.ledger_pages, 4, "lazy loading preserves pages");
    assert_eq!(
        Model::update(&mut state, Intent::Ledger(LedgerIntent::EnsureLoaded)),
        Effects::default()
    );
    Model::update(&mut state, Intent::JournalEdited);
    assert!(state.ledger_due, "read again at the next look");
    assert_eq!(state.ledger_pages, 4, "journal edits preserve pages");
    Model::update(&mut state, Intent::Ledger(LedgerIntent::Rescope));
    assert_eq!(state.ledger_pages, 1);
    Model::update(&mut state, Intent::CustomText("2x".to_owned()));
    Model::update(&mut state, Intent::SubmitCustom { enter: false });
    assert!(state.toast.is_none());
    Model::update(&mut state, Intent::SubmitCustom { enter: true });
    Model::update(&mut state, Intent::Close);
    assert_eq!(
        Model::update(&mut state, Intent::DrainToast)
            .toast
            .as_deref(),
        Some("SIM: could not read `2x` as a period - use 45m, 12h, 2d or 1w")
    );
    assert_eq!(
        Model::update(&mut state, Intent::DrainToast),
        Effects::default()
    );
}

#[test]
fn paper_ledger_folds_selection_and_session_edits_delegate_to_domain() {
    let mut state = State::default();
    let session = SessionKey::parse("X/record.csv").unwrap();
    let trade = trade_at(1000, 5);
    let reference = history::TradeRefs::default().next(&trade);
    Model::update(&mut state, loaded_ledger(vec![row("X", None, trade)]));
    let stale = state
        .project_ledger(LiveCloses::default(), TzOffset::new(0), PnlReader::plain())
        .unwrap();
    Model::update(
        &mut state,
        Intent::Ledger(LedgerIntent::View(LedgerViewChange {
            source: Some(SourceFilter::Replay.into()),
            ..Default::default()
        })),
    );
    Model::update(&mut state, Intent::InstallLedger(stale));
    assert!(state.sessions.cut.is_none());
    let cut = state
        .project_ledger(LiveCloses::default(), TzOffset::new(0), PnlReader::plain())
        .unwrap();
    Model::update(&mut state, Intent::InstallLedger(cut));
    assert!(state.sessions.cut.as_ref().unwrap().kept.is_empty());
    assert!(
        state
            .project_ledger(LiveCloses::default(), TzOffset::new(0), PnlReader::plain())
            .is_none()
    );
    Model::update(
        &mut state,
        Intent::Ledger(LedgerIntent::Session(SessionPress::Fold(
            session.clone(),
            true,
        ))),
    );
    assert!(state.sessions.view.folded.contains(&session));
    assert_eq!(state.sessions.focused.as_ref(), Some(&session));
    Model::update(
        &mut state,
        Intent::Ledger(LedgerIntent::Rows(Box::new(RowInput {
            select_saved: Some(Some((session.clone(), reference))),
            ..Default::default()
        }))),
    );
    assert!(state.sessions.focused.is_none());
    Model::update(
        &mut state,
        Intent::Ledger(LedgerIntent::Rows(Box::new(RowInput {
            select: Some(Some(2)),
            ..Default::default()
        }))),
    );
    assert_eq!(state.selected_trade, Some(2));
    assert!(state.sessions.selected_saved.is_none());
    let rename = JournalEdit::Rename {
        session: session.clone(),
        name: "Opening".to_owned(),
    };
    let result = Model::update(
        &mut state,
        Intent::Ledger(LedgerIntent::Rows(Box::new(RowInput {
            session: Some(SessionPress::Apply(rename.clone())),
            keyed: Some(SessionPress::StartRename(session.clone())),
            reveal_more: true,
            navigate: Some(LedgerAction::Navigate(1, 2)),
            ..Default::default()
        }))),
    );
    assert_eq!(
        result.ledger,
        Some(LedgerAction::Edit(rename)),
        "row edit wins before paging/navigation/key output"
    );
    assert_eq!(
        state.ledger_pages, 1,
        "the row's early return preserves paging"
    );
    assert!(
        state.sessions.edit.is_some(),
        "the key transition still executes"
    );
    let edit = state.sessions.edit.clone();
    Model::update(
        &mut state,
        Intent::Ledger(LedgerIntent::Rows(Box::new(RowInput {
            edit,
            ..Default::default()
        }))),
    );
    assert!(
        state.sessions.edit.is_none(),
        "an unreachable inline row cancels through domain policy"
    );
    Model::update(
        &mut state,
        Intent::Ledger(LedgerIntent::TagTarget(Some((
            session.clone(),
            reference,
            vec!["old".to_owned()],
        )))),
    );
    Model::update(
        &mut state,
        Intent::Ledger(LedgerIntent::TagText("#new".to_owned())),
    );
    assert_eq!(
        Model::update(&mut state, Intent::Ledger(LedgerIntent::SubmitTags)).ledger,
        Some(LedgerAction::Edit(JournalEdit::Tag {
            session,
            trade: reference,
            tags: vec!["#new".to_owned()]
        }))
    );
}

/// The ledger load leaves out the session's own journal files, read from the
/// env the account hands over: their closes are already in the venue, so
/// reading them again would count each one twice in the totals and export.
#[test]
fn the_ledger_load_excludes_the_session_journal_paths() {
    let scratch = crate::scratch::ScratchDir::new("report-ledger-exclude");
    let dir = scratch.path().join("paper");
    let live = dir.join("X").join("20260101-000000.csv");
    std::fs::create_dir_all(live.parent().unwrap()).unwrap();
    let trade = ClosedTrade::new(
        Side::Buy,
        Decimal::ONE,
        Decimal::from(100),
        Decimal::from(105),
        10,
        20,
    );
    let mut text = history::write_header("X", history::SessionSource::Live);
    text.push_str(&history::write_trade(&trade));
    std::fs::write(&live, text).unwrap();

    let ledger_rows = |exclude: &[std::path::PathBuf]| {
        let env = quantick_paper::report::snapshot::ReportEnv {
            symbol: "X",
            dir: &dir,
            session_journal_paths: exclude,
            session_trades: &[],
            session_trade_at: &[],
            session_trade_sources: &[],
            open: None,
            pnl: PnlReader::plain(),
        };
        let effects = Effects {
            load: Some(Load::Ledger(LedgerScope::Chart)),
            ..Effects::default()
        };
        let Some(Intent::LoadedLedger(ledger)) = io::local_effects(effects, &env).1 else {
            panic!("a ledger load answers with the loaded ledger");
        };
        ledger.history.rows.len()
    };
    assert_eq!(
        ledger_rows(&[]),
        1,
        "the file loads when nothing excludes it"
    );
    assert_eq!(
        ledger_rows(std::slice::from_ref(&live)),
        0,
        "the session's own file is left out"
    );
}

/// The chart highlights whichever row the ledger selected, journaled or of
/// this session, and a clear (a click on the chart, Escape) lets go of both.
#[test]
fn the_chart_pick_follows_either_row_and_a_clear_drops_both() {
    let mut state = State::default();
    let session = SessionKey::parse("X/a.csv").unwrap();
    let reference = history::TradeRefs::default().next(&trade_at(1000, 5));
    let select = |state: &mut State, input: RowInput| {
        Model::update(state, Intent::Ledger(LedgerIntent::Rows(Box::new(input))));
    };
    select(
        &mut state,
        RowInput {
            select_saved: Some(Some((session.clone(), reference))),
            ..Default::default()
        },
    );
    assert_eq!(
        state.chart_pick(),
        Some(ChartPick::Journaled(&session, reference))
    );
    Model::update(&mut state, Intent::Ledger(LedgerIntent::ClearSelection));
    assert_eq!(state.chart_pick(), None, "a clear drops the journaled pick");
    select(
        &mut state,
        RowInput {
            select: Some(Some(2)),
            ..Default::default()
        },
    );
    assert_eq!(state.chart_pick(), Some(ChartPick::Session(2)));
    Model::update(&mut state, Intent::Ledger(LedgerIntent::ClearSelection));
    assert_eq!(state.chart_pick(), None, "and the session one");
}

#[test]
fn a_named_pick_takes_the_click_path_and_refuses_a_row_the_ledger_lacks() {
    let mine = SessionKey::parse("X/a.csv").unwrap();
    let other = SessionKey::parse("Y/b.csv").unwrap();
    let (here, there) = (trade_at(5_000, 5), trade_at(9_000, -2));
    let mut rows = vec![row("X", None, here.clone()), row("Y", None, there.clone())];
    rows[0].session = Some(mine.clone());
    rows[1].session = Some(other.clone());
    let (at_here, at_there) = (rows[0].trade_ref, rows[1].trade_ref);
    let session = [trade_at(2_000, 1)];
    let live = LiveCloses {
        trades: &session,
        ..LiveCloses::default()
    };
    let centre = |trade: &ClosedTrade| Some(LedgerAction::centre(trade));
    // `None`: refused as unknown; `Some(navigate)`: picked, asking `navigate`.
    let cases = [
        (
            "this session's row",
            ChartPick::Session(0),
            Some(centre(&session[0])),
        ),
        (
            "a row past this session's closes",
            ChartPick::Session(1),
            None,
        ),
        (
            "a journaled row of this market",
            ChartPick::Journaled(&mine, at_here),
            Some(centre(&here)),
        ),
        (
            "another market's row moves no chart",
            ChartPick::Journaled(&other, at_there),
            Some(None),
        ),
        (
            "a place its session does not hold",
            ChartPick::Journaled(&mine, at_there),
            None,
        ),
    ];
    for (name, pick, expected) in cases {
        let mut state = State {
            history_cache: Some(history_rows(rows.clone())),
            ..State::default()
        };
        let answer = state.pick(Some(pick), live, "X");
        let Some(navigate) = expected else {
            assert_eq!(answer.err(), Some(PickRefusal::UnknownTrade), "{name}");
            assert_eq!(state.chart_pick(), None, "{name}: nothing picked");
            continue;
        };
        let intent = answer.unwrap_or_else(|_| panic!("{name}: refused"));
        let effects = Model::update(&mut state, intent);
        assert_eq!(effects.ledger, navigate, "{name}");
        assert_eq!(state.chart_pick(), Some(pick), "{name}: picked");
        let cleared = state
            .pick(None, live, "X")
            .expect("a clear is never refused");
        Model::update(&mut state, cleared);
        assert_eq!(state.chart_pick(), None, "{name}: cleared");
    }
}

/// Every journal change the report hears moves its journal generation; a
/// market change does not.
#[test]
fn journal_changes_move_the_journal_generation() {
    let mut state = State::default();
    for (row, intent, moved) in [
        ("write", Intent::JournalChanged, true),
        ("import", Intent::HistoryImported, true),
        ("edit", Intent::JournalEdited, true),
        ("folder", Intent::DirectoryChanged, true),
        ("market", Intent::SymbolChanged, false),
    ] {
        let before = state.journal_generation();
        Model::update(&mut state, intent);
        assert_eq!(state.journal_generation() != before, moved, "{row}");
    }
}
