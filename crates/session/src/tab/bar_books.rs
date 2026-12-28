//! Book facts for the tab's scripts. Every pane's asks go to the flow pane's
//! book worker ([`Tab::tape`]), the only one that sees depth; a time pane's
//! own worker is never asked. A feed with no book capture is never asked.

use quantick_chart::indicator_session::BookJoin;

use super::Tab;
use crate::tab_shell::TabShell;

impl<S: TabShell> Tab<S> {
    /// Join every pane's closed bars with their book facts: a pane holds its
    /// bars only while one of its scripts reads `book`, and one that starts
    /// reading it, or its events, replays its bars once to read them. While
    /// any script on the tab reads the book, its tape records prints with
    /// every layer off.
    pub(super) fn join_bar_books(&mut self, book_capture: bool) {
        let mut reads = false;
        let (mut asks, mut settle) = (Vec::new(), false);
        for pane in self.panes_mut() {
            let wants = pane.indicators.reads("book");
            reads |= wants;
            let mode = match (wants, book_capture) {
                (false, _) => BookJoin::Off,
                (true, false) => BookJoin::NoBook,
                (true, true) if pane.indicators.reads("events") => BookJoin::AskEvents,
                (true, true) => BookJoin::Ask,
            };
            let was = pane.indicator_worker.book_join();
            pane.indicator_worker.set_book_join(mode);
            if mode.replays_after(was) {
                pane.replay_indicators();
            }
            asks.extend(pane.indicator_worker.take_book_asks());
            settle |= pane.indicator_worker.take_book_settle();
        }
        let tape = self.tape_mut();
        tape.set_script_demand(reads && book_capture);
        for ask in asks {
            tape.ask_bar_book(ask);
        }
        // After the asks: a trader's edit queued behind them never waits on
        // the market.
        if settle {
            tape.settle_bar_books();
        }
    }
}

#[cfg(test)]
#[path = "bar_books_tests.rs"]
mod tests;
