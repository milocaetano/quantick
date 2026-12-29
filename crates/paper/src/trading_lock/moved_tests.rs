//! A family took over `WINFUT`: what stood on its day stands on `WIN*`, and a
//! section written for it is named.

use super::super::*;
use crate::scratch::ScratchDir;
use LockRule::{Cutoff, DailyLoss, Manual, Pause};
use quantick_engine::Side;

const OLD: RouteAsset<'static> = real("WINFUT");
const NOW: RouteAsset<'static> = real("WIN*");

const fn real(asset: &str) -> RouteAsset<'_> {
    RouteAsset {
        route: Route::Real,
        asset,
    }
}

fn rules(text: &str) -> LockRules {
    toml::from_str(text).expect("the rules read")
}

fn lock_under(text: &str) -> LockHandle {
    let lock = LockHandle::new(TradingLock::new(rules(text), None));
    tell(&lock, 9);
    lock
}

fn tell(lock: &LockHandle, hour: u16) {
    lock.tell(
        i64::from(hour) * 3_600_000,
        CivilDate::from_ymd(2026, 12, 28),
        ClockTime::hm(hour, 0),
    );
}

/// `WIN*` took `WINFUT` over; `still_used` as another feed says it.
fn moved(lock: &LockHandle, still_used: bool) {
    let to = AssetMove::from((vec!["WIN*".to_owned()], still_used));
    lock.tell_moves(["WINFUT", "WINZ26"].map(|old| (old.to_owned(), to.clone())));
}

fn lose(lock: &LockHandle, at: RouteAsset<'_>, points: i64) {
    let [one, entry, exit] = [1, 10_000, 10_000 - points].map(Decimal::from);
    let trade = ClosedTrade::new(Side::Buy, one, entry, exit, 0, 1);
    lock.record_close(at, &trade);
}

const LIMIT: &str = "[daily_loss]\nenabled = true\nlimit_points = \"1200\"\n";

/// Each way the old name's day may stand: the family refuses with its rule and
/// names the old one, other assets and routes do not, and no close is due.
#[test]
fn what_stands_on_the_old_names_day_stands_on_the_family() {
    type Way = fn(&LockHandle);
    let cases: [(&str, &str, Way, &str); 7] = [
        (
            "by hand",
            "",
            |lock| lock.lock_now(OLD).unwrap(),
            Manual.id(),
        ),
        (
            "by hand, warn mode",
            "mode = \"warn\"\n",
            |lock| lock.lock_now(OLD).unwrap(),
            Manual.id(),
        ),
        (
            "a pause by hand",
            "",
            |lock| lock.pause_now(OLD, 10).unwrap(),
            Pause.id(),
        ),
        (
            "limit reached",
            LIMIT,
            |lock| lose(lock, OLD, 1_200),
            DailyLoss.id(),
        ),
        (
            "too little left for one contract",
            LIMIT,
            |lock| lose(lock, OLD, 1_150),
            DailyLoss.id(),
        ),
        (
            "its own section's limit",
            "[daily_loss]\nenabled = true\nlimit_points = \"1200\"\n[assets.WINFUT.daily_loss]\nenabled = true\nlimit_points = \"300\"\n",
            |lock| lose(lock, OLD, 300),
            DailyLoss.id(),
        ),
        (
            "the cutoff reached after the move",
            "[cutoff]\nenabled = true\nat = \"12:00\"\n",
            |lock| {
                lose(lock, OLD, 10);
                moved(lock, false);
                assert_eq!(lock.judge(NOW, None), Answer::Pass, "before noon");
                tell(lock, 12);
            },
            Cutoff.id(),
        ),
    ];
    for (row, text, shut, rule) in cases {
        let lock = lock_under(text);
        shut(&lock);
        moved(&lock, false);
        let Answer::Refuse(why) = lock.judge(NOW, None) else {
            panic!("{row}: entries go on the family");
        };
        assert_eq!(why.rule.id, rule, "{row}");
        let named = "WINFUT is part of WIN* now, and its day stands: ";
        assert!(why.sentence.starts_with(named), "{row}: {}", why.sentence);
        let sim = RouteAsset {
            route: Route::Sim,
            ..NOW
        };
        for free in [real("WDO*"), sim] {
            assert_eq!(lock.judge(free, None), Answer::Pass, "{row}: {free:?}");
        }
        assert_eq!(lock.check_flatten(NOW), None, "{row}");
        assert_eq!(lock.flatten_due(NOW), None, "{row}");
        let seat = lock.seat();
        seat.tell_open(NOW, None);
        let report = lock.report();
        let view = (report.routes.iter()).find(|view| view.asset.as_deref() == Some("WIN*"));
        let view = view.expect("the family's row");
        assert!(view.locked, "{row}");
        assert_eq!(view.why.as_deref(), Some(why.sentence.as_str()), "{row}");
        assert_eq!(view.size_allowed_now.as_deref(), Some("0"), "{row}");
    }
}

/// Its losses open no position's close: only the family's own count.
#[test]
fn the_old_names_losses_are_not_the_familys() {
    let lock = lock_under(LIMIT);
    lose(&lock, OLD, 900);
    moved(&lock, false);
    lose(&lock, NOW, 900);
    let seat = lock.seat();
    seat.tell_open(NOW, Some(Decimal::from(-200)));
    assert_eq!(lock.check_flatten(NOW), None, "1100 of its own, not 2000");
    assert_eq!(lock.judge(NOW, None), Answer::Pass);
}

/// The stricter of the two holds, and neither lifts the other.
#[test]
fn a_refusal_of_either_name_stands_before_a_warning_of_the_other() {
    let text = "[daily_loss]\nenabled = true\nlimit_points = \"100\"\n\
                [assets.\"WIN*\"]\nmode = \"warn\"\n\
                [assets.\"WIN*\".daily_loss]\nenabled = true\nlimit_points = \"100\"\n";
    let lock = lock_under(text);
    lose(&lock, NOW, 100);
    assert!(matches!(lock.judge(NOW, None), Answer::Warn(_)));
    lose(&lock, OLD, 100);
    moved(&lock, false);
    let Answer::Refuse(why) = lock.judge(NOW, None) else {
        panic!("the old name's day refuses");
    };
    assert!(why.sentence.starts_with("WINFUT"), "{}", why.sentence);
    lock.lock_now(NOW).unwrap();
    let Answer::Refuse(own) = lock.judge(NOW, None) else {
        panic!("its own lock refuses");
    };
    assert!(own.sentence.starts_with("you locked"), "{}", own.sentence);
}

/// A day whose own orders still go with a warning holds nothing of the family,
/// and hides none of its rules.
#[test]
fn an_old_day_that_only_warns_holds_nothing_of_the_family() {
    let text = format!(
        "{LIMIT}[max_size]\nenabled = true\n[assets.WINFUT]\nmode = \"warn\"\n\
         [assets.WINFUT.daily_loss]\nenabled = true\nlimit_points = \"300\"\n"
    );
    let lock = lock_under(&text);
    lose(&lock, OLD, 400);
    assert!(matches!(lock.judge(OLD, None), Answer::Warn(_)));
    moved(&lock, false);
    assert_eq!(lock.judge(NOW, None), Answer::Pass);
    lose(&lock, NOW, 1_200);
    let Answer::Refuse(why) = lock.judge(NOW, None) else {
        panic!("its own limit refuses");
    };
    assert!(!why.sentence.contains("WINFUT"), "{}", why.sentence);
}

/// Of a pause and a lock for the date, and of two pauses, the longer is said,
/// also on a family that only warns.
#[test]
fn the_refusal_that_lasts_longest_is_said() {
    let row = |lock: &LockHandle| {
        let report = lock.report();
        let warns = report.day_on("real", "WIN*").expect("a day").warns;
        let mut rows = report.routes.into_iter();
        let row = rows.find(|row| row.asset.as_deref() == Some("WIN*"));
        (row.expect("the family's row"), warns)
    };
    for mode in ["warn", "refuse"] {
        let lock = lock_under(&format!("mode = \"{mode}\"\n"));
        lock.pause_now(NOW, 1).unwrap();
        lock.pause_now(OLD, 9).unwrap();
        moved(&lock, false);
        let (paused, warns) = row(&lock);
        assert_eq!(paused.pause_left_ms, Some(9 * 60_000), "{mode}");
        assert_eq!(paused.rule, Some(Pause), "{mode}");
        assert!(paused.why.unwrap().starts_with("WINFUT"), "{mode}");
        assert!(!warns, "{mode}: the order is refused");
        lock.lock_now(OLD).unwrap();
        assert_eq!(row(&lock).0.rule, Some(Manual), "{mode}");
    }
}

/// The lock of the old name is found again after a restart, and ends with its
/// date.
#[test]
fn the_old_names_lock_holds_the_family_after_a_restart_until_the_next_date() {
    let dir = ScratchDir::new("trading-lock-moved");
    let open = || {
        let [rules, day] = [store::RULES_FILE, store::DAY_FILE].map(|file| dir.path().join(file));
        let hosted = store::HostedLock::open(rules, day);
        tell(&hosted.handle, 9);
        moved(&hosted.handle, false);
        hosted
    };
    let hosted = open();
    hosted.handle.lock_now(OLD).unwrap();
    hosted.save();
    let hosted = open();
    assert!(matches!(hosted.handle.judge(NOW, None), Answer::Refuse(_)));
    let next = CivilDate::from_ymd(2026, 12, 29);
    hosted.handle.tell(90_000_000, next, ClockTime::hm(9, 0));
    moved(&hosted.handle, false);
    assert_eq!(hosted.handle.judge(NOW, None), Answer::Pass);
}

#[test]
fn a_section_of_the_old_name_is_named_with_the_one_to_use() {
    let old = "[assets.WINFUT.max_size]\nenabled = true\n";
    let both = &format!("{old}[assets.\"WIN*\".max_size]\nenabled = true\n");
    let cases = [
        (
            old,
            false,
            Some("[assets.WINFUT] becomes [assets.\"WIN*\"]"),
        ),
        (old, true, Some("Add [assets.\"WIN*\"]")),
        (both.as_str(), false, Some("then remove [assets.WINFUT]")),
        (both.as_str(), true, None),
        ("[assets.WDOFUT]\nenabled = false\n", false, None),
    ];
    for (text, still_used, wanted) in cases {
        let lock = lock_under(text);
        assert!(!lock.files_fault(), "{text}: no family is known yet");
        moved(&lock, still_used);
        assert_eq!(lock.files_fault(), wanted.is_some(), "{text}");
        let named = lock.report().moved_sections;
        let Some(wanted) = wanted else {
            assert_eq!(named, [], "{text}");
            continue;
        };
        let [section] = named.as_slice() else {
            panic!("{text}: {named:?}");
        };
        assert_eq!(section.section, "WINFUT");
        assert_eq!(section.use_instead, "WIN*");
        assert!(section.why.starts_with("[assets.WINFUT]"), "{section:?}");
        assert!(section.why.contains(wanted), "{section:?}");
    }
}

#[test]
fn a_name_the_file_writes_in_quotes_is_shown_as_the_file_writes_it() {
    let lock = lock_under("[assets.\"WDO$N\"]\nenabled = false\n");
    let to = AssetMove::from((vec!["WDO*".to_owned()], false));
    lock.tell_moves([("WDO$N".to_owned(), to)]);
    let why = &lock.report().moved_sections[0].why;
    let shown = "[assets.\"WDO$N\"] becomes [assets.\"WDO*\"]";
    assert!(why.contains(shown), "{why}");
}

/// With two, the text never leads to the same heading twice: that file reads
/// no more.
#[test]
fn of_two_old_sections_only_one_is_to_become_the_familys() {
    let lock = lock_under("[assets.WINFUT]\nenabled = false\n[assets.WINZ26]\nenabled = false\n");
    moved(&lock, false);
    let named = lock.report().moved_sections;
    assert_eq!(named.len(), 2);
    for (section, other) in named.iter().zip(["[assets.WINZ26]", "[assets.WINFUT]"]) {
        let only = format!("Do this for one section only: {other} is for WIN* too");
        assert!(section.why.contains(&only), "{}", section.why);
    }
}

/// The family's own spent limit outlasts a pause of the old name, and a pause
/// that only warns gives the one by hand no longer time.
#[test]
fn a_shorter_pause_of_the_old_name_is_not_said_for_a_longer_refusal() {
    let said = |lock: &LockHandle| {
        let Answer::Refuse(why) = lock.judge(NOW, None) else {
            panic!("refused");
        };
        let rows = lock.report().routes;
        let row = (rows.into_iter()).find(|row| row.asset.as_deref() == Some("WIN*"));
        let row = row.expect("the family's row");
        assert_eq!(row.why.as_deref(), Some(why.sentence.as_str()));
        (why, row.pause_left_ms)
    };
    let lock = lock_under(LIMIT);
    lose(&lock, NOW, 1_150);
    lock.pause_now(OLD, 5).unwrap();
    moved(&lock, false);
    let (why, _) = said(&lock);
    assert!(why.sentence.starts_with("50 pts left"), "{}", why.sentence);

    let lock =
        lock_under("mode = \"warn\"\n[pause]\nenabled = true\nafter_losses = 1\nminutes = 90\n");
    lose(&lock, OLD, 10);
    lock.pause_now(OLD, 5).unwrap();
    moved(&lock, false);
    let seat = lock.seat();
    seat.tell_open(NOW, None);
    let (why, left) = said(&lock);
    assert!(why.sentence.starts_with("WINFUT"), "{}", why.sentence);
    assert_eq!(left, Some(5 * 60_000));
    lock.pause_now(NOW, 30).unwrap();
    let (why, _) = said(&lock);
    assert!(why.sentence.starts_with("you paused"), "{}", why.sentence);
}

/// A lock by the old name holds the family at once, and taking the symbol off
/// the feed's list lifts it no sooner than its date ends.
#[test]
fn an_old_names_lock_holds_from_the_call_and_after_its_symbol_leaves_the_list() {
    let lock = lock_under("");
    moved(&lock, false);
    lock.lock_now(OLD).unwrap();
    assert!(
        matches!(lock.judge(NOW, None), Answer::Refuse(_)),
        "at once"
    );
    let other = AssetMove::from((vec!["WINF*".to_owned()], false));
    lock.tell_moves([("WINFUT".to_owned(), other)]);
    for held in [NOW, real("WINF*")] {
        let answer = lock.judge(held, None);
        assert!(matches!(answer, Answer::Refuse(_)), "on one feed: {held:?}");
    }
    lock.tell_moves([]);
    assert!(
        matches!(lock.judge(NOW, None), Answer::Refuse(_)),
        "taken off"
    );
    let next = CivilDate::from_ymd(2026, 12, 29);
    lock.tell(90_000_000, next, ClockTime::hm(9, 0));
    lock.tell_moves([]);
    assert_eq!(lock.judge(NOW, None), Answer::Pass);
    lock.lock_now(OLD).unwrap();
    assert_eq!(lock.judge(NOW, None), Answer::Pass, "forgotten by then");
}

/// Renamed by a set, it is named no more.
#[test]
fn a_renamed_section_is_named_no_more() {
    let lock = lock_under("[assets.WINFUT.max_size]\nenabled = true\n");
    moved(&lock, false);
    assert_eq!(lock.report().moved_sections.len(), 1);
    lock.set_rules(rules("[assets.\"WIN*\".max_size]\nenabled = true\n"))
        .unwrap();
    assert_eq!(lock.report().moved_sections, []);
    assert!(!lock.files_fault());
}
