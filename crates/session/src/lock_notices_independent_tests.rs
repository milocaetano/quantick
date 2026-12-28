//! Throwaway checks of the strip's rows: the exact end, long runs, chance.

use quantick_paper::plugin_api::notices::Level::{self, Block, Info, Warn};

use super::*;

fn said(level: Level, text: &str) -> Message {
    Message {
        from: "lock script",
        text: text.to_owned(),
        level,
    }
}

fn text(notices: &LockNotices) -> Option<(&str, u32)> {
    notices
        .message()
        .map(|said| (said.message.text.as_str(), said.times))
}

#[test]
fn it_stands_to_the_last_nanosecond_of_eight_seconds() {
    let start = Instant::now();
    let mut notices = LockNotices::default();
    notices.tick("WINX", None, start);
    notices.hear(said(Block, "no"), start, 0);
    notices.tick(
        "WINX",
        None,
        start + Duration::from_secs(8) - Duration::from_nanos(1),
    );
    assert_eq!(text(&notices), Some(("no", 1)));
    notices.tick("WINX", None, start + Duration::from_secs(8));
    assert_eq!(text(&notices), None);
}

#[test]
fn a_thousand_repeats_are_one_message_with_its_count() {
    let start = Instant::now();
    let mut notices = LockNotices::default();
    for at in 0..1_000 {
        let now = start + Duration::from_millis(at * 100);
        notices.tick("WINX", None, now);
        notices.hear(said(Warn, "slow"), now, 0);
    }
    assert_eq!(text(&notices), Some(("slow", 1_000)));
}

#[test]
fn two_locks_that_take_turns_keep_their_counts() {
    let start = Instant::now();
    let mut notices = LockNotices::default();
    notices.tick("WINX", None, start);
    for _ in 0..3 {
        notices.hear(said(Block, "one"), start, 0);
        notices.hear(said(Block, "two"), start, 0);
    }
    assert_eq!(text(&notices), Some(("two", 3)));
}

#[test]
fn by_chance_a_weaker_one_never_ends_a_stronger_early() {
    let start = Instant::now();
    let mut notices = LockNotices::default();
    let (mut seed, mut at) = (12_345_u64, 0_u64);
    let mut before: Option<(Level, u64)> = None;
    for _ in 0..50_000 {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let dice = seed >> 33;
        at += dice % 1_500;
        let now = start + Duration::from_millis(at);
        notices.tick("WINX", None, now);
        let left = notices.message().map(|said| said.message.level);
        if let Some((level, since)) = before.filter(|(_, since)| at - since < 8_000) {
            assert_eq!(left, Some(level), "ended early at {at} of {since}");
        }
        if left.is_none() {
            before = None;
        } else if before.is_none_or(|(_, since)| at - since >= 8_000) {
            before = left.map(|level| (level, at));
        }
        if dice % 3 == 0 {
            let level = [Info, Warn, Block][usize::try_from(dice / 3 % 3).expect("small")];
            let words = ["a", "b", "c"][usize::try_from(dice / 9 % 3).expect("small")];
            notices.hear(said(level, words), now, 0);
            let shown = notices.message().expect("something").message.level;
            assert!(shown >= level, "{shown:?} hides {level:?}");
            if shown == level {
                before = Some((level, at));
            }
        }
    }
}
