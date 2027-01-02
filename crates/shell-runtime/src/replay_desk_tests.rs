use quantick_feed::replay_download::{DownloadError, ManifestSource};

use crate::scratch::ScratchDir;
use quantick_engine::Side;
use quantick_engine::bar_registry::definitions::TICK;
use quantick_replay::Session;
use quantick_session::tab::test_support::{FakePort, TestTab, play_detached, trade};
use quantick_session::tab_core::Now;

use super::*;

#[test]
fn a_fetch_that_plays_is_refused_over_a_position_and_starts_nothing() {
    let mut state = State::default();
    state.folder = "replay".into();
    let mut io = ReplayIo::default();
    // An invented provider that answers, so only the position can refuse.
    io.get_data.lookup = Box::new(|_| {
        let source = ManifestSource::new(
            quantick_sources::config::provider_manifest("invented"),
            None,
        );
        Ok::<_, DownloadError>(Box::new(source))
    });
    let mut ask = DayFetchInput {
        provider: "invented".into(),
        symbol: "ABC".into(),
        day: Some("2026-03-16".into()),
        play: true,
        paused: false,
    };
    let held = Some("a position or order is open");

    for symbol in ["ABC", "../x"] {
        ask.symbol = symbol.into();
        let refusal = fetch(&mut state, &mut io, held, true, &ask).expect_err(symbol);
        let details = refusal.context.details.expect("details");
        assert_eq!(details["code"], "replay.refused", "{symbol}");
    }
    assert!(io.get_data.in_flight.is_none(), "no download was asked");
    assert!(!io.loader.is_loading(), "nothing was loaded");
}

#[test]
fn a_failed_look_up_is_answered_once_before_it_is_asked_anew() {
    let mut state = State::default();
    state.folder = "replay".into();
    let mut io = ReplayIo::default();
    io.get_data.lookup = Box::new(|_| {
        let source = ManifestSource::new(
            quantick_sources::config::provider_manifest("invented"),
            None,
        );
        Ok::<_, DownloadError>(Box::new(source))
    });
    io.get_data.choose("invented", "ABC", None);
    let (headline, fix) = ("no such market".to_owned(), None);
    io.get_data.phase = Phase::Failed { headline, fix };
    let ask = DayFetchInput {
        provider: "invented".into(),
        symbol: "ABC".into(),
        ..DayFetchInput::default()
    };

    let answer = fetch(&mut state, &mut io, None, true, &ask).expect("answered");
    assert_eq!((answer.busy, &*answer.status), (false, "no such market"));
    let again = fetch(&mut state, &mut io, None, true, &ask).expect("asked anew");
    assert_ne!(again.status, "no such market");
}

/// A replay folder with invented days of one market, and a panel whose source
/// answers.
fn saved_days(name: &str, folders: &[&str], days: &[&str]) -> (ScratchDir, State, ReplayIo) {
    let scratch = ScratchDir::new(name);
    let mut folder = scratch.path().to_path_buf();
    folder.extend(folders);
    std::fs::create_dir_all(&folder).expect("a folder");
    for day in days {
        let tape = format!(
            "# quantick-replay 1\n# symbol=ABC\n# timezone=+00:00\n\
             Date,Time,Price,Volume,Side\n{}-{}-{},12:00:00.000,100,1,B\n",
            &day[..4],
            &day[4..6],
            &day[6..]
        );
        std::fs::write(folder.join(format!("{day}.csv")), tape).expect("a day");
    }
    let mut state = State::default();
    state.folder = scratch.path().display().to_string();
    let mut io = ReplayIo::default();
    io.get_data.lookup = Box::new(|_| {
        let source = ManifestSource::new(
            quantick_sources::config::provider_manifest("invented"),
            None,
        );
        Ok::<_, DownloadError>(Box::new(source))
    });
    apply(&mut state, &mut io, Intent::Rescan);
    (scratch, state, io)
}

fn recording(state: &State, day: &str) -> Session {
    let sessions = &state.library.as_ref().expect("scanned").sessions;
    let label = format!("{}-{}-{}", &day[..4], &day[4..6], &day[6..]);
    let entry = sessions
        .iter()
        .find(|held| held.date.is_some_and(|date| date.label() == label))
        .expect("saved");
    Session::load(&entry.path, Default::default()).expect("loads")
}

#[test]
fn a_finished_day_looks_its_market_up_and_asks_again_when_the_page_returns() {
    let days = ["20260316", "20260318"];
    let (_scratch, state, mut io) = saved_days("replay-day-end", &["invented", "ABC"], &days);
    let over = recording(&state, "20260316");
    let served = |_: &str| true;

    let (quiet, _) = day_end(&state, &mut io, &over, false, served);
    assert!(quiet.is_none(), "a window that may not send asks nothing");
    let (look_up, next) = day_end(&state, &mut io, &over, true, served);
    let look_up = look_up.expect("asked when the day ends");
    assert_eq!((look_up.day, look_up.play), (None, false));
    let NextDay::Play { ask, partial } = next else {
        panic!("a later saved day");
    };
    assert_eq!((ask.day.as_deref(), ask.play), (Some("2026-03-18"), true));
    assert!(partial, "the source has not answered");
    assert_eq!(
        next_day_hint("2026-03-18", partial, true),
        "Play 2026-03-18. The source has not listed its days: one in between may be missing. \
         What is still open is closed at the last price"
    );

    io.get_data.choose("invented", "OTHER", None);
    let (away, _) = day_end(&state, &mut io, &over, true, served);
    assert!(away.is_none(), "the page is left where the trader took it");
    io.get_data.choose("invented", "ABC", None);
    let (back, _) = day_end(&state, &mut io, &over, true, served);
    assert!(back.is_some(), "asked again once the page returns");
    let (again, _) = day_end(&state, &mut io, &over, true, served);
    assert!(again.is_none(), "once while it stays");
    io.forget_day_end();
    let (finished_again, _) = day_end(&state, &mut io, &over, true, served);
    assert!(finished_again.is_some());

    let (_, last) = day_end(
        &state,
        &mut io,
        &recording(&state, "20260318"),
        true,
        served,
    );
    assert!(matches!(last, NextDay::Off(why) if why == "no later day known"));
}

/// A turned-off or download-less provider, and a tape that names none: the
/// saved later day still plays, and no look-up raises a notice.
#[test]
fn a_saved_next_day_plays_without_its_source() {
    let days = ["20260316", "20260318"];
    for folders in [&["invented", "ABC"][..], &[]] {
        let (_scratch, mut state, mut io) = saved_days("replay-saved-next", folders, &days);
        io.get_data.lookup = Box::new(|_| Err(DownloadError::TurnedOff("invented".to_owned())));
        let over = recording(&state, "20260316");

        let (look_up, next) = day_end(&state, &mut io, &over, true, |_| false);
        assert!(look_up.is_none(), "{folders:?}: nobody asked for a notice");
        let NextDay::Play { ask, partial } = next else {
            panic!("{folders:?}: a saved later day");
        };
        assert!(!partial, "a source that downloads no days lists none");
        fetch(&mut state, &mut io, None, false, &ask).expect("plays");
        assert!(
            state.loading.is_some() || io.loader.is_loading(),
            "{folders:?}"
        );
    }
}

/// At a replay's last print the tab sums the day into the line the strip and
/// `session.replay` show, sums it again after a later close, and drops it
/// after a seek back.
#[test]
fn a_finished_replay_sums_its_day_and_drops_it_on_a_seek_back() {
    let scratch = ScratchDir::new("replay-day-tab");
    let tape = "# quantick-replay 1\n# symbol=ABC\n# timezone=+00:00\n\
                Date,Time,Price,Volume,Side\n2026-03-16,12:00:00.000,100,1,B\n\
                2026-03-16,12:05:00.000,101,1,B\n";
    let path = scratch.path().join("20260316.csv");
    std::fs::write(&path, tape).expect("a day");
    let session = Session::load(&path, Default::default()).expect("loads");
    let at = session.day_start_ms();
    let dir = scratch.path().join("trades");
    let mut tab: TestTab = Tab::new(
        0,
        "binance".to_owned(),
        "ABC".to_owned(),
        TICK.of(50),
        FakePort::default(),
        dir,
        Now {
            at: std::time::Instant::now(),
            wall_ms: 0,
        },
    );
    play_detached(&mut tab, session);
    tab.paper.set_symbol("ABC");
    let trade = |tab: &mut TestTab, id: u64| {
        let print = |agg_id: u64| quantick_engine::Trade {
            timestamp_ms: at + i64::try_from(agg_id).expect("small ids"),
            ..trade(agg_id)
        };
        tab.paper.seed(&print(id - 1));
        tab.paper.market(Side::Buy);
        tab.paper.on_trade(&print(id));
        tab.paper.market(Side::Sell);
        tab.paper.on_trade(&print(id + 1));
    };
    let read = |tab: &mut TestTab, finished: bool| {
        tab.port.playback.as_mut().expect("playing").finished = finished;
        tab.tell_feed();
        (tab.link.replay.as_ref()).and_then(|replay| replay.result_line())
    };

    trade(&mut tab, 10);
    assert_eq!(read(&mut tab, false), None);
    let first = read(&mut tab, true).expect("a line at the last print");
    assert!(first.contains("1 trades"), "{first}");
    trade(&mut tab, 20);
    let late = read(&mut tab, true).expect("still there");
    assert!(late.contains("2 trades"), "{late}");
    assert_eq!(read(&mut tab, false), None);
}
