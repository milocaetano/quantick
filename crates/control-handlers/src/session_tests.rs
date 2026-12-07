//! The session scopes walk the window's open tabs, each answering for
//! itself: rows come in screen order under the tabs' ids.
use super::*;
use crate::test_support::{PaperDesk, TabsWindow};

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
    let path = std::path::Path::new("recordings/WINJ26_2026-03-16.csv");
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
    assert_eq!(session.file_name, "WINJ26_2026-03-16.csv");
    assert_eq!(session.side_source.as_deref(), Some("tick_rule"));
    assert_eq!(
        session.trace.file_name,
        "WINJ26_2026-03-16.csv.control-trace.jsonl"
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
