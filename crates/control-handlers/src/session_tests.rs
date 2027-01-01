//! The session scopes walk the window's open tabs, each answering for
//! itself: rows come in screen order under the tabs' ids.
use super::*;
use crate::test_support::{PaperDesk, TabsWindow, trade};

/// One tab: its market, its paper desk, and the recording it plays, if any,
/// a third of the way through and paused.
struct Tab {
    symbol: &'static str,
    desk: PaperDesk,
    recording: Option<Session>,
}

impl SessionTab for Tab {
    fn symbol(&self) -> &str {
        self.symbol
    }
    fn desk(&self) -> &dyn TradeDesk {
        &self.desk
    }
    fn replay(&self) -> Option<ReplayReading<'_>> {
        Some(ReplayReading {
            session: self.recording.as_ref()?,
            playing: false,
            finished: false,
            position_ms: 2_000,
            start_ms: 1_000,
            end_ms: 4_000,
            elapsed_ms: 1_000,
            progress: 1.0 / 3.0,
            speed: 2.0,
            rewinds: 1,
            day_prints: (1, 3),
            result: Some("Day: no trades".to_owned()),
        })
    }
}

fn tab(symbol: &'static str) -> Tab {
    let mut account = quantick_paper::PaperAccount::with_trades_dir(std::path::PathBuf::from(
        "no-such-trades-folder",
    ));
    account.set_symbol(symbol);
    Tab {
        symbol,
        desk: PaperDesk::new(account),
        recording: None,
    }
}

/// A linked recording reads its playback as sampled, says how its sides were
/// decided, and names the control trace beside it from its own file.
#[test]
fn the_replay_scope_reads_a_linked_recording_and_names_its_trace() {
    let text = "# quantick,csv,1
# symbol=WINJ26
# timezone=-03:00
# side_source=tick_rule
                Date,Time,Price,Volume,Side
                2026-03-16,10:01:08.000,182035,12,B
";
    let path = std::path::Path::new("recordings/WINJ26_20260316.csv");
    let session = Session::from_text(path, text, quantick_replay::ParseOptions::default())
        .expect("fixture session parses");
    let mut playing = tab("WINJ26");
    playing.recording = Some(session);
    let window = TabsWindow::new(vec![(3, playing)]);
    let context = CaptureContext {
        captured_at_unix_ms: 0,
    };
    let replay = project_replay(&window, context);
    let row = &replay.tabs[0];
    assert!(row.replaying);
    let session = row.session.as_ref().expect("the recording reads");
    assert_eq!(session.file_name, "WINJ26_20260316.csv");
    assert_eq!(session.result.as_deref(), Some("Day: no trades"));
    assert_eq!(session.date.as_deref(), Some("2026-03-16"));
    assert_eq!(session.side_source.as_deref(), Some("tick_rule"));
    assert_eq!(
        session.trace.file_name,
        "WINJ26_20260316.csv.control-trace.jsonl"
    );
    // A capture does no file I/O: it names the sidecar the gateway answers
    // for and never stats it, present or not.
    assert!(!session.trace.state.available);
    assert_eq!(
        session.trace.state.reason.as_deref(),
        Some("trace_state_is_served_by_the_gateway_not_by_a_capture")
    );
    assert_eq!(
        (
            session.position_unix_ms,
            session.elapsed_ms,
            session.speed.as_ref().map(|s| s.as_str())
        ),
        (2_000, 1_000, Some("2"))
    );
    assert_eq!(
        (session.played_trades, session.total_trades),
        (WireU64::new(1), WireU64::new(3))
    );
}

#[test]
fn the_paper_and_replay_scopes_read_each_open_tab_in_screen_order() {
    let window = TabsWindow::new(vec![(7, tab("WINZ26")), (2, tab("WDOZ26"))]);
    let context = CaptureContext {
        captured_at_unix_ms: 0,
    };

    let paper = project_paper(&window, context);
    let rows: Vec<(u64, &str, bool)> = paper
        .tabs
        .iter()
        .map(|row| (row.tab_id.get(), row.symbol.as_str(), row.flat))
        .collect();
    assert_eq!(rows, [(7, "WINZ26", true), (2, "WDOZ26", true)]);

    let replay = project_replay(&window, context);
    let rows: Vec<(u64, bool)> = replay
        .tabs
        .iter()
        .map(|row| (row.tab_id.get(), row.replaying || row.session.is_some()))
        .collect();
    assert_eq!(rows, [(7, false), (2, false)]);

    let keys = revision(&window);
    assert_eq!(
        keys.iter().map(|key| key.tab_id).collect::<Vec<_>>(),
        [7, 2]
    );
}

/// The paper scope reads a flat desk, then the position a market buy opened,
/// quantity and entry as exact decimal strings, under its named provenance.
#[test]
fn the_paper_scope_reads_a_flat_desk_then_the_open_position() {
    let mut window = TabsWindow::new(vec![(1, tab("WINZ26"))]);
    let context = CaptureContext {
        captured_at_unix_ms: 0,
    };
    let read = |window: &TabsWindow<Tab>| {
        let paper = project_paper(window, context);
        serde_json::to_value(&paper.tabs[0]).expect("a row serializes")
    };
    let flat = read(&window);
    assert_eq!(flat["flat"], true);
    assert!(flat["position"].is_null());
    assert_eq!(flat["provenance"], "paper_trading_session_ledger");

    let desk = &mut window.tabs[0].1.desk;
    desk.seed(&trade(0, 100));
    desk.market(quantick_engine::Side::Buy);
    desk.on_trade(&trade(1, 100));
    let open = read(&window);
    assert_eq!(open["flat"], false);
    assert_eq!(open["position"]["side"], "buy");
    assert_eq!(
        open["position"]["quantity"], "1",
        "quantity crosses as an exact decimal string, never an f64"
    );
    assert_eq!(open["position"]["average_entry_price"], "100");
    assert_eq!(open["closed_trade_count"], "0");
    assert_eq!(open["working_orders_truncated"], false);
}
