use quantick_feed::replay_download::{DownloadError, ManifestSource};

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
        let refusal = fetch(&mut state, &mut io, held, &ask).expect_err(symbol);
        let details = refusal.context.details.expect("details");
        assert_eq!(details["code"], "replay.refused", "{symbol}");
    }
    assert!(io.get_data.in_flight.is_none(), "no download was asked");
    assert!(!io.loader.is_loading(), "nothing was loaded");
}
