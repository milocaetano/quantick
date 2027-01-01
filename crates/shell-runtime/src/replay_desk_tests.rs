use quantick_feed::replay_download::{DownloadError, ManifestSource};

use crate::scratch::ScratchDir;
use quantick_replay::Session;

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
