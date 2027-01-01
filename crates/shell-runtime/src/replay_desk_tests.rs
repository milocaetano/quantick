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

#[test]
fn a_finished_day_looks_its_market_up_once_and_offers_the_next_saved_day() {
    let scratch = ScratchDir::new("replay-day-end");
    let tape = "# quantick-replay 1\n# symbol=ABC\n# timezone=+00:00\n\
                Date,Time,Price,Volume,Side\n2026-03-16,12:00:00.000,100,1,B\n";
    let folder = scratch.path().join("invented").join("ABC");
    std::fs::create_dir_all(&folder).expect("a folder");
    let mut state = State::default();
    state.folder = scratch.path().display().to_string();
    let mut io = ReplayIo::default();
    let path = |day: &str| folder.join(format!("{day}.csv"));
    for day in ["20260316", "20260318"] {
        std::fs::write(path(day), tape).expect("a day");
    }
    apply(&mut state, &mut io, Intent::Rescan);
    let session = |day: &str| Session::load(&path(day), Default::default()).expect("loads");

    let (unfocused, _) = day_end(&state, &mut io, &session("20260316"), false);
    assert!(unfocused.is_none(), "only the focused window asks");
    let (look_up, next) = day_end(&state, &mut io, &session("20260316"), true);
    let look_up = look_up.expect("asked when the day ends");
    assert_eq!((look_up.day, look_up.play), (None, false));
    let NextDay::Play(next) = next else {
        panic!("a later saved day");
    };
    assert_eq!((next.day.as_deref(), next.play), (Some("2026-03-18"), true));
    let (again, _) = day_end(&state, &mut io, &session("20260316"), true);
    assert!(again.is_none(), "once for one recording");

    let (_, last) = day_end(&state, &mut io, &session("20260318"), true);
    assert!(matches!(last, NextDay::Off(why) if why == "no later day known"));
}
