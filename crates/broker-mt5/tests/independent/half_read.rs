//! Every state the bridge sends for seconds on end is half of a fill, and an
//! exit is pressed: how long it waits, where it ends and what is said.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use quantick_trading::BrokerVenue;

use super::desk::{Desk, Exit};
use super::random::log;

/// States a tenth of a second apart, each half read for `ms`; pressed at the
/// first. Then the market is quiet for a while.
fn half_read_for(start: i64, adds: bool, most: i64, ms: i64) -> Result<(), String> {
    let mut desk = Desk::new(start);
    let (mut waited, mut turned) = (None, false);
    let pressed = desk.now;
    for tick in 0..ms / 100 {
        desk.now += 100;
        desk.exchange.now = desk.now;
        desk.exchange.accept();
        desk.exchange.fill_all();
        turned |= desk.exchange.net.signum() * start.signum() < 0;
        desk.exchange.torn_part(most, adds);
        desk.poll();
        if tick == 0 {
            desk.said.clear();
            desk.exit(Exit::Flatten);
        }
        if waited.is_none() && !desk.venue.exit_waits() {
            waited = Some(desk.now - pressed);
        }
    }
    for _ in 0..20 {
        desk.pump(100);
        desk.exchange.fill_all();
        turned |= desk.exchange.net.signum() * start.signum() < 0;
    }
    desk.pump(100);
    let (net, shown) = (desk.exchange.net, desk.shown());
    let said = desk.close_refused() || desk.said_unknown();
    let closes: Vec<_> = (desk.exchange.log.iter())
        .filter(|line| line.contains("close"))
        .collect();
    let line = format!(
        "HALF READ {start}, adds {adds}, by {most}, for {ms} ms: waited {waited:?}, turned {turned}, ends {net}, shown {shown}, said {said}, {closes:?}"
    );
    log(&line);
    if turned || net != shown || (net != 0 && !said) {
        return Err(line);
    }
    Ok(())
}

/// Six seconds is as long as an exit waits for a whole state. After that it
/// may close too little, and that has to be said; never too much.
#[test]
fn an_exit_after_states_half_read_for_long_is_never_silent_nor_turned() {
    let mut wrong = Vec::new();
    for start in [500, -500] {
        for adds in [false, true] {
            for most in [1, 3] {
                for ms in [2_000, 5_900, 6_500, 9_000] {
                    wrong.extend(half_read_for(start, adds, most, ms).err());
                }
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{} wrong\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}
