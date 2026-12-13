use super::*;

const HOLD: TapeHold = TapeHold {
    last_print_ms: 100_000,
    window_ms: 15_000,
};

/// With no hold the clock is what it always was; a hold stops the window and
/// not the clock, so its release lands on the time it really is.
#[test]
fn a_hold_stops_the_window_and_its_release_finds_the_clock_where_it_ran() {
    let mut tape = PaneTape::default();
    tape.follow_live(true, Some(100_000), 0);
    tape.follow_live(true, Some(100_000), 60_000);
    assert_eq!(tape.lane_now_ms(true), Some(160_000));
    assert_eq!(tape.window_cap_ms(), None);

    tape.set_hold(Some(HOLD));
    assert_eq!(tape.lane_now_ms(true), Some(106_750));
    assert_eq!(tape.window_cap_ms(), Some(106_750));
    tape.follow_live(true, Some(100_000), 120_000);
    assert_eq!(tape.lane_now_ms(true), Some(106_750), "it stays held");

    tape.set_hold(None);
    assert_eq!(tape.lane_now_ms(true), Some(220_000));
}

/// A print moves the hold with it: the next frame's window is the clock's again.
#[test]
fn the_first_print_releases_the_window() {
    let mut tape = PaneTape::default();
    tape.follow_live(true, Some(100_000), 0);
    tape.set_hold(Some(HOLD));
    tape.follow_live(true, Some(160_000), 60_000);
    tape.set_hold(Some(TapeHold {
        last_print_ms: 160_000,
        ..HOLD
    }));
    assert_eq!(tape.lane_now_ms(true), Some(160_000));
}

/// The market clock runs for every pane, native tape or not, held or not,
/// and a replay puts it at the playhead short of the next unapplied print.
#[test]
fn the_market_clock_runs_without_a_native_tape_and_through_a_hold() {
    let mut tape = PaneTape::default();
    assert_eq!(tape.market_now_ms(), None, "no print, no clock");
    tape.follow_live(false, Some(100_000), 0);
    tape.set_hold(Some(HOLD));
    tape.follow_live(false, Some(100_000), 30_000);
    assert_eq!(tape.market_now_ms(), Some(130_000));
    tape.follow_replay(false, 125_000, Some(100_000), Some(120_000));
    assert_eq!(
        tape.market_now_ms(),
        Some(120_000),
        "short of the next print"
    );
}

#[test]
fn a_pane_without_a_native_tape_still_has_no_clock() {
    let mut tape = PaneTape::default();
    tape.follow_live(false, Some(100_000), 0);
    tape.set_hold(Some(HOLD));
    assert_eq!(tape.lane_now_ms(false), None);
    assert_eq!(
        tape.window_cap_ms(),
        Some(106_750),
        "its worker's edge holds"
    );
}

#[test]
fn another_market_forgets_the_hold() {
    let mut tape = PaneTape::default();
    tape.set_hold(Some(HOLD));
    tape.reset_clock();
    assert_eq!(tape.window_cap_ms(), None);
}
