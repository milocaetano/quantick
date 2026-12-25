use quantick_paper::report::chart_trades::ChartPick;
use quantick_paper::report::sessions::{SessionKey, TradeRef};

use super::{journaled_trade_selection, session_trade_selection};

/// A session pick publishes as `paper_trade_row`, a journaled one as
/// `journaled_trade`, and no pick as neither.
#[test]
fn a_pick_publishes_on_its_own_selection_row() {
    let session = SessionKey::parse("BTCUSDT/a.csv").unwrap();
    let at = TradeRef {
        opened_ms: 1_000,
        closed_ms: 2_000,
        nth: 1,
    };
    let cases = [
        ("session row", Some(ChartPick::Session(3)), Some(3), None),
        (
            "journaled row",
            Some(ChartPick::Journaled(&session, at)),
            None,
            Some(2_000),
        ),
        ("no pick", None, None, None),
    ];
    for (row, pick, row_index, closed) in cases {
        let live = session_trade_selection(pick);
        assert_eq!(
            live.as_ref().map(|it| it.row_index.get()),
            row_index,
            "{row}"
        );
        assert!(
            live.is_none_or(|it| it.provenance == "paper_trading_session_ledger"),
            "{row}"
        );
        let journaled = journaled_trade_selection(pick);
        assert_eq!(
            journaled.as_ref().map(|it| it.closed_unix_ms),
            closed,
            "{row}"
        );
        assert!(
            journaled.is_none_or(|it| it.session == "BTCUSDT/a.csv" && it.nth == 1),
            "{row}"
        );
    }
}
