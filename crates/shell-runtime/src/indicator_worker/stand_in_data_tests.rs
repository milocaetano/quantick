//! What the chart is told a slot reads while another version of its script
//! runs, on the real engine: it asks for the book, or for its events, by that.

use std::sync::Arc;

use quantick_chart::indicator_session::{
    IndicatorCommand, IndicatorEvent, IndicatorSession, IndicatorSource, InputsRebound,
    SessionEffects, SlotId,
};
use quantick_chart::indicator_views::IndicatorViews;
use quantick_engine::test_support::flat_bar;
use quantick_indicators::FootprintBar;
use quantick_indicators::script_flow::Book;
use quantick_strategy::script_runtime::ScriptRuntime;

use super::book_data_tests::full_bar;

const BROKEN: &str = "indicator('half done'); plot(;";
const EVENTS: &str = r#"indicator("events", { data: ["events"] });
plot(book.events?.list.length ?? -1, "events");"#;
const BOOK: &str = r#"indicator("book", { data: ["book"] });
plot(book.final ? 1 : 0, "final");"#;
const NOTHING: &str = "indicator('plain'); plot(close[0], 'close');";
/// Reads the events, and throws on any bar that has history before it.
const EVENTS_THROWS: &str = r#"indicator("events", { data: ["events"] });
plot(book.events?.list.length ?? -1, "events");
if (close[1] > 0) throw new Error("no");"#;
const STRATEGY: &str = r#"strategy("events", { data: ["events"] });
plot(book.events?.list.length ?? -1, "events");"#;
const STRATEGY_BROKEN: &str = "strategy('events'); plot(;";

const BOTH: &[&str] = &["book", "events"];
const BOOK_ALONE: &[&str] = &["book"];

struct Events<'a>(&'a mut IndicatorViews);

impl SessionEffects for Events<'_> {
    fn event(&mut self, event: IndicatorEvent) {
        self.0.apply(event);
    }
    fn inputs_rebound(&mut self, _: InputsRebound<'_>) {}
    fn javascript(&self) -> Option<&'static dyn ScriptRuntime> {
        Some(crate::scripts::script_runtime())
    }
}

/// One script slot on one chart.
struct Chart {
    session: IndicatorSession,
    views: IndicatorViews,
    slot: SlotId,
}

fn script(text: &str) -> IndicatorSource {
    IndicatorSource::Script {
        name: "mine.js".to_owned(),
        text: text.to_owned(),
    }
}

/// Three bars given with every book event they hold.
fn history_of_events() -> IndicatorCommand {
    let bar = |n: i64| {
        let mut bar = FootprintBar::from(flat_bar(n * 1_000, n * 1_000 + 999));
        bar.flow.book = Book::Given(Arc::new(full_bar()));
        bar
    };
    IndicatorCommand::Backfilled((0..3).map(bar).collect())
}

fn history(bars: i64) -> IndicatorCommand {
    let bar = |n: i64| flat_bar(n * 1_000, n * 1_000 + 999).into();
    IndicatorCommand::Backfilled((0..bars).map(bar).collect())
}

impl Chart {
    /// The chart as it starts: the file first, the history after it.
    fn started(file: &str, good: Option<&str>, bars: i64) -> Self {
        let mut views = IndicatorViews::new();
        let slot = views.allocate_slot("script.mine.js");
        let mut chart = Self {
            session: IndicatorSession::new(),
            views,
            slot,
        };
        let source = script(file);
        chart.send(IndicatorCommand::Add { slot, source });
        if let Some(good) = good {
            let good = script(good);
            chart.send(IndicatorCommand::StandBy { slot, good });
        }
        chart.send(history(bars));
        chart
    }

    fn send(&mut self, command: IndicatorCommand) {
        let mut effects = Events(&mut self.views);
        let mut applying = self.session.begin_batch([(0, &command)].into_iter());
        applying.apply(0, command, &mut 0, &mut effects);
        applying.finish_applying().publish(&mut effects);
    }

    fn reload(&mut self, file: &str) {
        let (slot, source) = (self.slot, script(file));
        self.send(IndicatorCommand::Reload { slot, source });
    }

    /// The book kinds the chart is told of, and whether an older version draws.
    fn reads(&self) -> (Vec<&str>, bool) {
        let kinds = BOTH.iter().copied().filter(|kind| self.views.reads(kind));
        (kinds.collect(), self.views.all()[0].stale.is_some())
    }
}

#[test]
fn a_chart_is_told_what_the_version_that_draws_reads() {
    let rows = [
        // The file, the version standing by, what is read, whether it is stale.
        (EVENTS, Some(NOTHING), BOTH, false),
        (BROKEN, Some(EVENTS), BOTH, true),
        (BROKEN, Some(BOOK), BOOK_ALONE, true),
        (BROKEN, Some(NOTHING), &[], true),
        (EVENTS_THROWS, Some(BOOK), BOOK_ALONE, true),
        (EVENTS_THROWS, Some(NOTHING), &[], true),
        (EVENTS_THROWS, None, BOTH, false),
        // Neither runs: the file keeps the slot.
        (EVENTS_THROWS, Some(BROKEN), BOTH, false),
        (BROKEN, Some(EVENTS_THROWS), &[], false),
    ];
    for (file, good, kinds, stale) in rows {
        let chart = Chart::started(file, good, 3);
        assert_eq!(chart.reads(), (kinds.to_vec(), stale), "{file} / {good:?}");
    }
}

#[test]
fn mending_the_file_tells_what_the_mended_one_reads() {
    let rows = [
        (Some(NOTHING), EVENTS, BOTH),
        (Some(EVENTS), BOOK, BOOK_ALONE),
        (Some(EVENTS), NOTHING, &[]),
        (None, EVENTS, BOTH),
    ];
    for (good, mended, kinds) in rows {
        let mut chart = Chart::started(BROKEN, good, 3);
        chart.reload(mended);
        assert_eq!(
            chart.reads(),
            (kinds.to_vec(), false),
            "{good:?} / {mended}"
        );
    }
}

#[test]
fn a_reload_that_fails_goes_on_reading_what_the_older_version_reads() {
    let mut chart = Chart::started(EVENTS, None, 3);
    chart.reload(BROKEN);
    assert_eq!(chart.reads(), (BOTH.to_vec(), true));
    let mut chart = Chart::started(BOOK, None, 3);
    chart.reload(EVENTS_THROWS);
    assert_eq!(chart.reads(), (BOOK_ALONE.to_vec(), true));
}

/// A file that a replay finds running again takes the slot back, with what it
/// reads.
#[test]
fn a_file_that_takes_its_slot_back_on_a_replay_is_read_again() {
    let mut chart = Chart::started(EVENTS_THROWS, Some(BOOK), 3);
    assert_eq!(chart.reads(), (BOOK_ALONE.to_vec(), true));
    chart.send(history(1));
    assert_eq!(chart.reads(), (BOTH.to_vec(), false));
}

#[test]
fn a_slot_with_nothing_running_reads_nothing() {
    let mut chart = Chart::started(STRATEGY, None, 3);
    assert_eq!(chart.reads(), (BOTH.to_vec(), false));
    chart.reload(STRATEGY_BROKEN);
    assert_eq!(chart.reads(), (vec![], false), "a stopped strategy");
    chart.reload(STRATEGY);
    assert_eq!(chart.reads(), (BOTH.to_vec(), false), "mended");

    // The older version stood in over one bar, and throws over three.
    let mut chart = Chart::started(BROKEN, Some(EVENTS_THROWS), 1);
    assert_eq!(chart.reads(), (BOTH.to_vec(), true));
    chart.send(history(3));
    assert_eq!(chart.reads(), (vec![], false), "neither version runs");
}

/// The pane stops asking for events once the older version draws, so the next
/// replay runs the file without them: it takes the slot back and is given its
/// events by one more replay, which settles it again.
#[test]
fn a_file_that_fails_on_its_events_alone_gives_way_when_they_come() {
    let file = r#"indicator("events", { data: ["events"] });
if (book.events !== null) throw new Error("no");
plot(0, "events");"#;
    let mut chart = Chart::started(file, Some(BOOK), 3);
    assert_eq!(chart.reads(), (BOTH.to_vec(), false));
    for _ in 0..2 {
        chart.send(history_of_events());
        assert_eq!(chart.reads(), (BOOK_ALONE.to_vec(), true));
        chart.send(history(3));
        assert_eq!(chart.reads(), (BOTH.to_vec(), false));
    }
}
