use quantick_chart::indicator_session::{BookJoin, IndicatorEvent};
use quantick_orderflow::ConfigDoor as _;

use crate::tab::test_support::{TestTab, tab, tab_with_history};

/// A script on the flow pane that reads the book.
fn reads_book(tab: &mut TestTab) {
    reads(tab, vec!["book"]);
}

fn reads(tab: &mut TestTab, kinds: Vec<&'static str>) {
    let views = &mut tab.flow_pane.indicators;
    let shown = views.all().first().map(|view| view.slot);
    let slot = shown.unwrap_or_else(|| {
        views.show_unloaded_script("absorption.js", "absorption".into(), String::new())
    });
    views.apply(IndicatorEvent::Reads { slot, kinds });
}

#[test]
fn a_pane_whose_scripts_read_no_book_holds_nothing_and_asks_for_no_prints() {
    let mut tab = tab();
    tab.join_bar_books(true);
    assert_eq!(tab.flow_pane.indicator_worker.book_join(), BookJoin::Off);
    assert!(!tab.tape().config().script_demand);
}

#[test]
fn a_feed_with_no_book_releases_the_bars_at_once_and_asks_nobody() {
    let mut tab = tab();
    reads_book(&mut tab);
    tab.join_bar_books(false);
    assert_eq!(tab.flow_pane.indicator_worker.book_join(), BookJoin::NoBook);
    assert!(
        !tab.tape().config().script_demand,
        "there is no book to label"
    );
}

#[test]
fn a_script_reading_the_book_holds_its_pane_and_records_prints() {
    let mut tab = tab_with_history(12);
    reads_book(&mut tab);
    tab.join_bar_books(true);
    assert_eq!(tab.flow_pane.indicator_worker.book_join(), BookJoin::Ask);
    assert!(
        tab.tape().config().script_demand,
        "prints recorded with every layer off"
    );
    assert!(tab.tape().config().records_prints());
    assert!(
        tab.flow_pane.indicator_worker.held_for_books() > 0,
        "its bars are replayed once, held for their facts"
    );
}

#[test]
fn a_script_that_starts_reading_events_replays_the_pane_once_for_them() {
    let mut tab = tab_with_history(12);
    reads_book(&mut tab);
    tab.join_bar_books(true);
    let held = tab.flow_pane.indicator_worker.held_for_books();
    reads(&mut tab, vec!["book", "events"]);
    tab.join_bar_books(true);
    let worker = &tab.flow_pane.indicator_worker;
    assert_eq!(worker.book_join(), BookJoin::AskEvents);
    let replayed = worker.held_for_books();
    assert!(replayed > held, "its bars were run without their events");
    tab.join_bar_books(true);
    let worker = &tab.flow_pane.indicator_worker;
    assert_eq!(worker.held_for_books(), replayed, "once");
}

/// An older version of a script that stands in for a broken file may read less
/// than the file does, or more.
#[test]
fn a_pane_asks_by_what_the_version_that_draws_reads() {
    let mut tab = tab_with_history(12);
    let steps: [(&[&'static str], BookJoin, bool); 6] = [
        (&["book", "events"], BookJoin::AskEvents, true),
        (&["book"], BookJoin::Ask, false),
        (&["book", "events"], BookJoin::AskEvents, true),
        (&[], BookJoin::Off, false),
        (&["book"], BookJoin::Ask, true),
        (&["book", "events"], BookJoin::AskEvents, true),
    ];
    for (at, (kinds, mode, replays)) in steps.into_iter().enumerate() {
        reads(&mut tab, kinds.to_vec());
        let held = tab.flow_pane.indicator_worker.held_for_books();
        tab.join_bar_books(true);
        let worker = &tab.flow_pane.indicator_worker;
        assert_eq!(worker.book_join(), mode, "step {at}");
        assert_eq!(worker.held_for_books() > held, replays, "step {at}");
        assert_eq!(tab.tape().config().script_demand, !kinds.is_empty());
    }
}
