use super::*;
use crate::indicator_session::{IndicatorCommand, IndicatorEvent, InputsRebound};
use crate::indicator_views::{IndicatorView, IndicatorViews};
use quantick_engine::{Bar, Side, Trade, golden};
use quantick_indicators::javascript::fake::{BREAKS, FAKE_RUNTIME, STEADY, closes, closes_up_to};
use quantick_indicators::script_runtime::ScriptRuntime;

const BROKEN: &str = "indicator(\"half done\");\nplot(;\n";
/// The history's highest close; the live bar closes above it.
const HIGH: i64 = 105;

struct Events<'a>(&'a mut IndicatorViews);

impl SessionEffects for Events<'_> {
    fn event(&mut self, event: IndicatorEvent) {
        self.0.apply(event);
    }
    fn inputs_rebound(&mut self, _: InputsRebound<'_>) {}
    fn javascript(&self) -> Option<&'static dyn ScriptRuntime> {
        Some(&FAKE_RUNTIME)
    }
}

/// One script slot on one chart.
struct Chart {
    session: IndicatorSession,
    views: IndicatorViews,
    slot: SlotId,
}

/// One bar closing at each of `closes`.
fn bars(closes: std::ops::RangeInclusive<i64>) -> Vec<Bar> {
    let trades: Vec<Trade> = closes
        .map(|close| Trade {
            agg_id: close as u64,
            timestamp_ms: close * 1_000,
            price: close.into(),
            quantity: 1.into(),
            side: Side::Buy,
        })
        .collect();
    golden::replay(&mut quantick_engine::TickBarBuilder::new(1), &trades)
}

fn script(text: &str) -> IndicatorSource {
    IndicatorSource::Script {
        name: "mine.js".to_owned(),
        text: text.to_owned(),
    }
}

impl Chart {
    fn new() -> Self {
        let mut views = IndicatorViews::new();
        let slot = views.allocate_slot("script.mine.js");
        Self {
            session: IndicatorSession::new(),
            views,
            slot,
        }
    }

    /// One worker batch.
    fn send(&mut self, commands: Vec<IndicatorCommand>) {
        let mut effects = Events(&mut self.views);
        let mut applying = self.session.begin_batch(commands.iter().enumerate());
        for (index, command) in commands.into_iter().enumerate() {
            applying.apply(index, command, &mut 0, &mut effects);
        }
        applying.finish_applying().publish(&mut effects);
    }

    fn add(&self, file: &str) -> IndicatorCommand {
        let (slot, source) = (self.slot, script(file));
        IndicatorCommand::Add { slot, source }
    }

    fn stand_by(&self, good: &str) -> IndicatorCommand {
        let (slot, good) = (self.slot, script(good));
        IndicatorCommand::StandBy { slot, good }
    }

    /// The chart as it starts: the script first, the history after it.
    fn started(file: &str, good: Option<&str>) -> Self {
        let mut chart = Self::new();
        chart.send(vec![chart.add(file)]);
        if let Some(good) = good {
            chart.send(vec![chart.stand_by(good)]);
        }
        chart.send(vec![history()]);
        chart
    }

    fn view(&self) -> &IndicatorView {
        &self.views.all()[0]
    }

    /// Which version draws, whether it is stale, whether it is in error.
    fn shows(&self) -> (&str, bool, bool) {
        let view = self.view();
        let title = view.descriptor.title.as_str();
        (title, view.stale.is_some(), view.error.is_some())
    }

    fn check(&self) -> Option<&FileCheck> {
        self.views.file_check(self.slot)
    }
}

fn history() -> IndicatorCommand {
    IndicatorCommand::Backfilled(bars(101..=HIGH).into_iter().map(Into::into).collect())
}

fn live() -> IndicatorCommand {
    IndicatorCommand::BarClosed(bars(HIGH + 1..=HIGH + 1)[0].clone().into())
}

#[test]
fn a_file_draws_unless_it_fails_and_a_good_version_stands_by() {
    let (old, new) = (closes("old", 2), closes("new", 3));
    let throws = closes_up_to("throws", 3, HIGH - 1);
    let throws_too = closes_up_to("throws too", 2, HIGH - 2);
    let rows = [
        ("broken file", BROKEN, Some(&old), ("old", true, false)),
        (
            "file that throws",
            &throws,
            Some(&old),
            ("old", true, false),
        ),
        ("newer good file", &new, Some(&old), ("new", false, false)),
        ("same text", &new, Some(&new), ("new", false, false)),
        ("broken, no copy", BROKEN, None, ("mine.js", false, true)),
        ("throws, no copy", &throws, None, ("throws", false, true)),
        (
            "broken, and the copy throws",
            BROKEN,
            Some(&throws_too),
            ("mine.js", false, true),
        ),
        (
            "both throw",
            &throws,
            Some(&throws_too),
            ("throws", false, true),
        ),
    ];
    for (case, file, good, expected) in rows {
        let chart = Chart::started(file, good.map(String::as_str));
        assert_eq!(chart.shows(), expected, "{case}");
        if expected.0 != "mine.js" && !expected.2 {
            assert_eq!(chart.view().rows, 5, "{case}: over the whole history");
        }
        let kept = match chart.check() {
            Some(FileCheck::RanClean(text)) => Some(text.as_str()),
            _ => None,
        };
        let clean = (!expected.1 && !expected.2).then_some(file);
        assert_eq!(kept, clean, "{case}: only a clean file is worth keeping");
        assert_eq!(
            chart.session.live_instances(),
            usize::from(expected.0 != "mine.js")
        );
    }
}

#[test]
fn the_good_version_draws_whichever_order_the_two_arrive_in() {
    let old = closes("old", 2);
    let mut chart = Chart::new();
    chart.send(vec![chart.add(BROKEN), chart.stand_by(&old), history()]);
    assert_eq!(chart.shows(), ("old", true, false), "in one batch");

    let mut chart = Chart::new();
    chart.send(vec![history()]);
    chart.send(vec![chart.add(BROKEN)]);
    chart.send(vec![chart.stand_by(&old)]);
    assert_eq!(chart.shows(), ("old", true, false), "history first");

    let mut chart = Chart::started(&old, None);
    let (slot, source) = (chart.slot, script(BROKEN));
    chart.send(vec![IndicatorCommand::Reload { slot, source }]);
    assert_eq!(chart.shows(), ("old", true, false), "good, then broken");
    chart.send(vec![history()]);
    assert_eq!(chart.shows(), ("old", true, false), "and after a replay");
}

#[test]
fn mending_the_file_removes_the_mark() {
    let mut chart = Chart::started(BROKEN, Some(&closes("old", 2)));
    let slot = chart.slot;
    let still = script("indicator(\"half done\");\nplot(;;\n");
    chart.send(vec![IndicatorCommand::Reload {
        slot,
        source: still,
    }]);
    assert_eq!(chart.shows(), ("old", true, false), "broken another way");
    let mended = closes("mended", 4);
    let source = script(&mended);
    chart.send(vec![IndicatorCommand::Reload { slot, source }]);
    assert_eq!(chart.shows(), ("mended", false, false));
    assert_eq!(chart.check(), Some(&FileCheck::RanClean(mended)));
}

/// The bars closing from `low` to `high`, replayed from scratch.
fn replay(low: i64, high: i64) -> IndicatorCommand {
    IndicatorCommand::Rebuild(bars(low..=high).into_iter().map(Into::into).collect(), None)
}

/// A file that fails on a live bar stops with its error, and no older version
/// takes over while it runs; the next replay has the bar in its history, and
/// gives way as any failed replay does.
#[test]
fn a_file_that_throws_on_a_live_bar_stops_until_the_next_replay() {
    let file = closes_up_to("newer", 3, HIGH);
    let mut chart = Chart::started(&file, Some(&closes("old", 2)));
    assert_eq!(chart.shows(), ("newer", false, false));
    chart.send(vec![live()]);
    assert_eq!(chart.shows(), ("newer", false, true));
    assert_eq!(chart.check(), Some(&FileCheck::RanClean(file.clone())));
    chart.send(vec![replay(101, HIGH + 1)]);
    assert_eq!(chart.shows(), ("old", true, false));

    let mut chart = Chart::started(&file, None);
    chart.send(vec![live()]);
    chart.send(vec![replay(101, HIGH + 1)]);
    assert_eq!(chart.shows(), ("newer", false, true), "nothing stands by");
}

/// Older history arrives after newer: the file runs clean over the first piece
/// and fails on a later one, then runs again over bars it can read.
#[test]
fn the_file_is_judged_again_on_every_replay() {
    let (file, old) = (closes_up_to("newer", 3, 200), closes("old", 2));
    let mut chart = Chart::started(&file, Some(&old));
    assert_eq!(chart.shows(), ("newer", false, false));
    for _ in 0..2 {
        chart.send(vec![replay(199, 201)]);
        assert_eq!(chart.shows(), ("old", true, false));
        let Some(FileCheck::StoodIn { older, .. }) = chart.check() else {
            panic!("the host is told");
        };
        assert_eq!(older, &old, "the version to keep");
        chart.send(vec![replay(101, 200)]);
        assert_eq!(chart.shows(), ("newer", false, false));
        assert_eq!(chart.check(), Some(&FileCheck::RanClean(file.clone())));
    }
}

#[test]
fn a_strategy_is_never_replaced_by_an_older_source_nor_kept() {
    let old = closes("old", 2);
    let cut_short = "strategy (\"half done\"";
    let renamed = "const s = strategy;\ns(\"half done\"";
    for (case, file, good) in [
        ("strategy that throws", BREAKS.source, old.as_str()),
        ("strategy that does not load", cut_short, &old),
        ("strategy by another name", renamed, &old),
        ("older strategy", BROKEN, STEADY.source),
    ] {
        let chart = Chart::started(file, Some(good));
        let (_, stale, error) = chart.shows();
        assert_eq!((stale, error), (false, true), "{case}");
    }
    let chart = Chart::started(STEADY.source, None);
    assert_eq!(chart.shows(), ("Steady rise", false, false));
    assert_eq!(chart.check(), Some(&FileCheck::Strategy), "none is kept");
}

/// Saved broken while it runs, a strategy leaves nothing of the version before
/// it on the chart, an indicator it was included; mended, it runs again.
#[test]
fn a_strategy_reloaded_broken_stops_with_its_error() {
    let old = closes("old", 2);
    let cut_short = "strategy (\"half done\"";
    for (case, running, standby, file, reason) in [
        ("throws", STEADY.source, None, BREAKS.source, "third bar"),
        ("does not load", STEADY.source, None, cut_short, "JS_SYNTAX"),
        ("was an indicator", &old, None, cut_short, "JS_SYNTAX"),
        ("was one, throws", &old, None, BREAKS.source, "third bar"),
        ("is one now", STEADY.source, None, BROKEN, "JS_SYNTAX"),
        (
            "over an older one",
            BROKEN,
            Some(&*old),
            cut_short,
            "JS_SYNTAX",
        ),
    ] {
        let mut chart = Chart::started(running, standby);
        let slot = chart.slot;
        let reload = |text: &str| {
            let source = script(text);
            vec![IndicatorCommand::Reload { slot, source }]
        };
        chart.send(reload(file));
        for _ in 0..2 {
            let view = chart.view();
            let error = view.error.as_ref().map(|error| error.message.as_str());
            assert!(
                error.is_some_and(|error| error.contains(reason)),
                "{case}: {error:?}"
            );
            assert_eq!(view.stale, None, "{case}");
            assert_eq!(
                chart.session.live_instances(),
                usize::from(file == BREAKS.source)
            );
            chart.send(vec![replay(101, 200)]);
        }
        chart.send(reload(STEADY.source));
        assert_eq!(chart.shows(), ("Steady rise", false, false), "{case}");
    }
}

/// The host names the saved values by the inputs of the version that ran, also
/// after another broken one.
#[test]
fn a_stopped_strategy_still_tells_the_inputs_it_ran_with() {
    let mut chart = Chart::started(STEADY.source, None);
    let slot = chart.slot;
    let ran = chart.view().descriptor.inputs.clone();
    assert!(!ran.is_empty());
    for broken in ["strategy(\"half", "strategy(\"done"] {
        let source = script(broken);
        chart.send(vec![IndicatorCommand::Reload { slot, source }]);
        let view = chart.view();
        assert!(view.error.is_some());
        assert_eq!(view.descriptor.inputs, ran);
        assert_eq!(view.input_values, [InputValue::Int(14)]);
    }
}

#[test]
fn a_file_not_run_over_any_bar_has_proved_nothing() {
    let mut chart = Chart::new();
    chart.send(vec![chart.add(&closes("new", 3))]);
    assert_eq!(chart.check(), None);
}

/// The unread file is an error like any other, and gives way like any other.
#[test]
fn an_unread_file_gives_way_with_its_reason() {
    let mut chart = Chart::new();
    let slot = chart.slot;
    let source = IndicatorSource::Unread {
        name: "mine.js".to_owned(),
        message: "not text".to_owned(),
        legible: "indicator(".to_owned(),
    };
    chart.send(vec![IndicatorCommand::Add { slot, source }]);
    assert_eq!(chart.shows(), ("mine.js", false, true));
    chart.send(vec![chart.stand_by(&closes("old", 2)), history()]);
    assert_eq!(chart.shows(), ("old", true, false));
    assert_eq!(chart.view().stale.as_deref(), Some("mine.js: not text"));
}

/// The older version took the slot before any bar came, then fails over them
/// too: the error shown is the file's, not the older version's, and it draws
/// again over bars it can read.
#[test]
fn an_older_version_that_fails_leaves_the_file_its_own_error() {
    let old = closes_up_to("old", 2, HIGH);
    for (file, reason) in [
        (BROKEN.to_owned(), "JS_SYNTAX"),
        (closes_up_to("newer", 3, 1), "too high"),
    ] {
        let mut chart = Chart::started(&file, Some(&old));
        for _ in 0..2 {
            assert_eq!(chart.shows(), ("old", true, false));
            chart.send(vec![replay(101, HIGH + 1)]);
            let view = chart.view();
            assert_eq!(view.stale, None);
            let error = view.error.as_ref().expect("the file's error");
            assert!(error.message.contains(reason), "{}", error.message);
            assert_ne!(view.descriptor.title, "old");
            chart.send(vec![history()]);
        }
    }
}

#[test]
fn an_unread_strategy_keeps_its_error() {
    let mut chart = Chart::new();
    let slot = chart.slot;
    let source = IndicatorSource::Unread {
        name: "mine.js".to_owned(),
        message: "not text".to_owned(),
        legible: "strategy(".to_owned(),
    };
    chart.send(vec![IndicatorCommand::Add { slot, source }]);
    chart.send(vec![chart.stand_by(&closes("old", 2)), history()]);
    assert_eq!(chart.shows(), ("mine.js", false, true));
}

/// The version a reload replaced is the last that worked, not the one the
/// chart started with: also after a save that failed, after the same text
/// saved again, and when it drew in place of a broken file.
#[test]
fn a_reload_that_fails_later_gives_way_to_the_version_it_replaced() {
    let (first, second) = (closes("first", 2), closes("second", 3));
    let rows = [
        ("no other", second.as_str(), None),
        ("an older one", &second, Some(first.as_str())),
        ("in place of a broken file", BROKEN, Some(&second)),
    ];
    for (case, file, at_start) in rows {
        for between in [None, Some(BROKEN), Some(second.as_str())] {
            let mut chart = Chart::started(file, at_start);
            let slot = chart.slot;
            let third = closes_up_to("third", 4, HIGH);
            for text in between.into_iter().chain([third.as_str(), &third]) {
                let source = script(text);
                chart.send(vec![IndicatorCommand::Reload { slot, source }]);
            }
            assert_eq!(
                chart.shows(),
                ("third", false, false),
                "{case}, {between:?}"
            );
            chart.send(vec![replay(101, HIGH + 1)]);
            assert_eq!(
                chart.shows(),
                ("second", true, false),
                "{case}, {between:?}"
            );
            let Some(FileCheck::StoodIn { older, .. }) = chart.check() else {
                panic!("{case}: the host is told");
            };
            assert_eq!(older, &second, "{case}");
        }
    }
}
