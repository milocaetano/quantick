//! Each row of the message: how long, how many, and which one stands.

use quantick_paper::plugin_api::notices::Level::{self, Block, Info, Warn};
use quantick_paper::trading_lock::{LockRules, TradingLock};

use super::*;

/// The strip of one chart and the second it is.
struct Strip {
    notices: LockNotices,
    day: LockHandle,
    start: Instant,
    second: u64,
}

fn day() -> LockHandle {
    LockHandle::new(TradingLock::new(LockRules::default(), None))
}

impl Strip {
    fn new() -> Self {
        let mut strip = Self {
            notices: LockNotices::default(),
            day: day(),
            start: Instant::now(),
            second: 0,
        };
        strip.at(0);
        strip
    }

    fn now(&self) -> Instant {
        self.start + Duration::from_secs(self.second)
    }

    fn at(&mut self, second: u64) -> Option<(&str, u32, i64)> {
        self.second = second;
        let now = self.now();
        self.notices.tick("WINX", Some(&self.day), now);
        let said = self.notices.message()?;
        Some((&said.message.text, said.times, said.at_ms))
    }

    fn say(&mut self, level: Level, text: &str) {
        let message = Message {
            from: "lock script",
            text: text.to_owned(),
            level,
        };
        let now = self.now();
        let at_ms = i64::try_from(self.second).expect("small") * 1_000;
        self.notices.hear(message, now, at_ms);
    }
}

#[test]
fn a_message_leaves_after_eight_seconds_and_a_repeat_counts_and_starts_them_afresh() {
    let mut strip = Strip::new();
    strip.say(Block, "too far");
    assert_eq!(strip.at(7), Some(("too far", 1, 0)));
    strip.say(Block, "too far");
    assert_eq!(strip.at(14), Some(("too far", 2, 7_000)));
    assert_eq!(strip.at(15), None);
    strip.say(Block, "too far");
    assert_eq!(strip.at(16), Some(("too far", 1, 15_000)), "a new run");
}

#[test]
fn a_weaker_message_waits_for_a_stronger_one_and_none_is_lost() {
    let mut strip = Strip::new();
    strip.say(Info, "entered with 1");
    strip.say(Block, "too far");
    assert_eq!(strip.at(1), Some(("too far", 1, 0)), "stronger: at once");
    strip.say(Warn, "careful");
    strip.say(Warn, "careful");
    assert_eq!(strip.at(7), Some(("too far", 1, 0)), "weaker: it waits");
    assert_eq!(strip.at(8), Some(("careful", 2, 1_000)), "strongest first");
    assert_eq!(strip.at(16), Some(("entered with 1", 1, 0)));
    assert_eq!(strip.at(24), None);
}

#[test]
fn of_the_same_level_the_newest_shows_and_waits() {
    let mut strip = Strip::new();
    strip.say(Block, "too far");
    strip.say(Block, "a loss day");
    assert_eq!(strip.at(1), Some(("a loss day", 1, 0)));
    strip.say(Warn, "first");
    strip.say(Warn, "second");
    assert_eq!(strip.at(8), Some(("second", 1, 1_000)));
    assert_eq!(strip.at(16), None);
}

#[test]
fn another_market_or_another_day_forgets_everything() {
    let mut strip = Strip::new();
    strip.say(Block, "too far");
    strip.say(Warn, "careful");
    strip.day = day();
    assert_eq!(strip.at(1), None);
    strip.say(Block, "too far");
    let now = strip.now();
    strip.notices.tick("WDOX", Some(&strip.day), now);
    assert_eq!(strip.notices.message(), None);
}

#[test]
fn the_strip_is_about_the_chart_that_sent_the_order() {
    let mut strip = Strip::new();
    assert_eq!(strip.notices.chart(), None);
    strip.notices.from_chart(Some(1));
    strip.say(Warn, "careful");
    strip.notices.from_chart(Some(2));
    assert_eq!(strip.notices.chart(), Some(1), "said of the first");
    strip.say(Warn, "careful");
    assert_eq!(strip.notices.chart(), Some(2), "said again of the other");
    strip.notices.from_chart(Some(3));
    assert!(ask(&mut strip, "risk.js"));
    assert_eq!(strip.notices.chart(), Some(3), "the question leads");
    assert!(strip.notices.take_question("pause", "WINX").is_some());
    assert_eq!(strip.notices.chart(), Some(2));
}

/// Ask the pause question, by `by`, for 30 seconds from now.
fn ask(strip: &mut Strip, by: &str) -> bool {
    let asks = YesNo {
        by: by.to_owned(),
        ..pause_question()
    };
    let now = strip.now();
    strip.notices.ask(asks, now)
}

/// The second it is, and the lock whose question ended unanswered then.
fn ended(strip: &mut Strip, second: u64) -> Option<String> {
    strip.second = second;
    let now = strip.now();
    let ended = strip.notices.tick("WINX", Some(&strip.day), now);
    ended.map(|(asks, day)| {
        assert!(day.same(&strip.day));
        asks.by
    })
}

fn left(strip: &Strip) -> Option<u64> {
    strip.notices.question().map(|(_, left)| left)
}

#[test]
fn a_question_stands_for_its_seconds_with_its_message_and_runs_out_once() {
    let mut strip = Strip::new();
    assert!(ask(&mut strip, "a.js"));
    strip.say(Block, "three losses");
    assert_eq!(left(&strip), Some(30));
    assert_eq!(ended(&mut strip, 29), None);
    assert_eq!(left(&strip), Some(1));
    assert!(strip.at(29).is_some(), "its message stays beside it");
    assert_eq!(ended(&mut strip, 30).as_deref(), Some("a.js"));
    assert_eq!((left(&strip), strip.at(30)), (None, None), "both left");
    assert_eq!(ended(&mut strip, 31), None);
}

#[test]
fn the_sentence_said_with_a_question_stands_above_it_and_another_for_its_eight_seconds() {
    let mut strip = Strip::new();
    strip.say(Block, "too big");
    strip.at(3);
    assert!(ask(&mut strip, "a.js"));
    strip.say(Warn, "two losses");
    assert_eq!(strip.at(4), Some(("two losses", 1, 3_000)));
    strip.say(Block, "too far");
    assert_eq!(strip.at(5), Some(("too far", 1, 4_000)));
    assert_eq!(strip.at(12), Some(("two losses", 1, 3_000)));
    strip.say(Warn, "two losses");
    assert_eq!(strip.at(32), Some(("two losses", 2, 12_000)));
    assert_eq!(ended(&mut strip, 33).as_deref(), Some("a.js"));
    assert_eq!(strip.at(33), None);
}

#[test]
fn an_answer_leaves_the_sentence_the_rest_of_its_time() {
    let mut strip = Strip::new();
    strip.say(Warn, "two losses");
    strip.at(2);
    assert!(ask(&mut strip, "a.js"));
    strip.say(Warn, "two losses");
    strip.at(4);
    assert!(strip.notices.take_question("pause", "WINX").is_some());
    assert_eq!(strip.at(9), Some(("two losses", 2, 2_000)));
    assert_eq!(strip.at(10), None);
}

#[test]
fn one_question_stands_and_the_same_one_waits_a_minute() {
    let mut strip = Strip::new();
    assert!(ask(&mut strip, "a.js"));
    assert!(!ask(&mut strip, "b.js"), "one at a time");
    let (asked, day) = strip
        .notices
        .take_question("pause", "WINX")
        .expect("it stands");
    assert!(asked.by == "a.js" && day.same(&strip.day));
    let mut take = |id, symbol| strip.notices.take_question(id, symbol).is_some();
    assert!(!take("pause", "WINX"), "once");
    assert!(ask(&mut strip, "b.js"), "another lock's");
    let mut take = |id, symbol| strip.notices.take_question(id, symbol).is_some();
    assert!(!take("other", "WINX") && !take("pause", "WDOX"));
    assert!(take("pause", "WINX"));
    assert_eq!(ended(&mut strip, 59), None);
    assert!(!ask(&mut strip, "a.js"), "asked 59 s ago");
    assert_eq!(ended(&mut strip, 60), None);
    assert!(ask(&mut strip, "a.js"));
}

#[test]
fn on_another_market_or_day_a_question_ends_unanswered() {
    for other_day in [false, true] {
        let mut strip = Strip::new();
        assert!(ask(&mut strip, "a.js"));
        let now = strip.now();
        let (symbol, day) = if other_day {
            ("WINX", day())
        } else {
            ("WDOX", strip.day.clone())
        };
        let ended = strip.notices.tick(symbol, Some(&day), now);
        assert!(ended.is_some_and(|(_, day)| day.same(&strip.day)));
        assert_eq!(left(&strip), None);
    }
    let mut none = LockNotices::default();
    let now = Instant::now();
    let _ = none.tick("WINX", None, now);
    assert!(!none.ask(pause_question(), now), "no day to keep a yes on");
}
