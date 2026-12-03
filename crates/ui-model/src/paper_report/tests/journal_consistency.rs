//! Currency quotes used by the first scoped report and subsequent journal reloads.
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
