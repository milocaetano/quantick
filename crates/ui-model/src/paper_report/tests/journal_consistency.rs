//! Report choices and rates installed from local journal receipts.
use super::*;
use quantick_paper::report::snapshot::ReportEnv;

#[test]
fn scoped_open_and_reload_install_the_current_journals_fx_rates() {
    let scratch = crate::scratch::ScratchDir::new("scoped-report-rates");
    let dir = scratch.join("paper");
    let session = SessionKey::parse("X/open.csv").unwrap();
    scratch.write(
        "paper/X/open.csv",
        &(history::write_header("X", history::SessionSource::Live)
            + &history::write_trade(&trade_at(1_000, 7))),
    );
    let env = ReportEnv {
        dir: &dir,
        symbol: "X",
        session_journal_paths: &[],
        session_trades: &[],
        session_trade_at: &[],
        session_trade_sources: &[],
        open: None,
        pnl: PnlReader::plain(),
    };
    let mut state = State::default();
    let day = CivilDate::from_ymd(1970, 1, 1);
    let usd = Currency::new("USD").unwrap();
    let brl = Currency::new("BRL").unwrap();
    for quote in [5, 7] {
        std::fs::write(
            quantick_paper::rates::store_path(&dir),
            format!("1970-01-01,USD,BRL,{quote}\n"),
        )
        .unwrap();
        let effects = if state.report_open() {
            Model::update(&mut state, Intent::ReloadReport)
        } else {
            Effects {
                load: Some(Load::Scoped(
                    ReportRequest::Session {
                        session: session.clone(),
                        day: None,
                    },
                    TzOffset::new(0),
                )),
                ..Default::default()
            }
        };
        let receipt = io::local_effects(effects, &env).1.unwrap();
        Model::update(&mut state, receipt);
        assert!(state.report_open());
        assert!(state.report_scope().is_some());
        assert_eq!(
            state.report_rates.get(&usd, &brl, day),
            Some(Decimal::from(quote))
        );
    }
}

#[test]
fn chart_open_and_picker_share_the_identity_of_empty_journal_folders() {
    let scratch = crate::scratch::ScratchDir::new("chart-symbol-picker");
    let dir = scratch.join("paper");
    std::fs::create_dir_all(dir.join("BTCUSDT")).unwrap();
    std::fs::create_dir_all(scratch.join("real-trades/btcusdt")).unwrap();
    let folded = dir.join("btcusdt").is_dir();
    let env = ReportEnv {
        dir: &dir,
        symbol: "btcusdt",
        session_journal_paths: &[],
        session_trades: &[],
        session_trade_at: &[],
        session_trade_sources: &[],
        open: None,
        pnl: PnlReader::plain(),
    };
    let mut state = State::default();
    let apply = |state: &mut State, intent| {
        let effects = Model::update(state, intent);
        let receipt = io::local_effects(effects, &env).1.unwrap();
        Model::update(state, receipt);
    };
    apply(&mut state, Intent::Open(env.symbol.to_owned()));
    let checked = if folded { "BTCUSDT" } else { "btcusdt" };
    let choices = state.symbol_choices(env.pnl);
    assert_eq!(choices.len(), if folded { 1 } else { 2 });
    assert_eq!(
        choices
            .iter()
            .filter(|(_, tick, _)| *tick)
            .map(|(name, _, _)| name.as_str())
            .collect::<Vec<_>>(),
        [checked]
    );
    assert!(!state.filters_narrowed(env.symbol));
    apply(&mut state, Intent::ToggleSymbol(checked.to_owned()));
    assert!(state.report_symbols_chosen().is_empty());
    for _ in 0..2 {
        apply(&mut state, Intent::Symbols(["MISSING".to_owned()].into()));
        assert_eq!(state.report_symbol(), Some("MISSING"));
    }
}
