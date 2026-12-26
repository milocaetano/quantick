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
            usize::from(case != "broken, no copy")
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

/// A version that ran clean over the history and fails later, on a live bar,
/// shows its error: an older one never takes over while the chart runs. It
/// stays the version kept, since it is the last that ran clean.
#[test]
fn a_file_that_throws_on_a_live_bar_stops_with_its_error() {
    let file = closes_up_to("newer", 3, HIGH);
    let mut chart = Chart::started(&file, Some(&closes("old", 2)));
    assert_eq!(chart.shows(), ("newer", false, false));
    chart.send(vec![live()]);
    assert_eq!(chart.shows(), ("newer", false, true));
    let rebuilt = bars(101..=HIGH + 1).into_iter().map(Into::into).collect();
    chart.send(vec![IndicatorCommand::Rebuild(rebuilt, None)]);
    assert_eq!(chart.shows(), ("newer", false, true), "nor on a replay");
    assert_eq!(chart.check(), Some(&FileCheck::RanClean(file)));
}

#[test]
fn a_strategy_is_never_replaced_by_an_older_source_nor_kept() {
    let old = closes("old", 2);
    let cut_short = "strategy (\"half done\"";
    for (case, file, good) in [
        ("strategy that throws", BREAKS.source, old.as_str()),
        ("strategy that does not load", cut_short, &old),
        ("older strategy", BROKEN, STEADY.source),
    ] {
        let chart = Chart::started(file, Some(good));
        let (_, stale, error) = chart.shows();
        assert_eq!((stale, error), (false, true), "{case}");
    }
    let chart = Chart::started(STEADY.source, None);
    assert_eq!(chart.shows(), ("Steady rise", false, false));
    assert_eq!(chart.check(), None, "no copy of a strategy is offered");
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
    };
    chart.send(vec![IndicatorCommand::Add { slot, source }]);
    assert_eq!(chart.shows(), ("mine.js", false, true));
    chart.send(vec![chart.stand_by(&closes("old", 2)), history()]);
    assert_eq!(chart.shows(), ("old", true, false));
    assert_eq!(chart.view().stale.as_deref(), Some("mine.js: not text"));
}
