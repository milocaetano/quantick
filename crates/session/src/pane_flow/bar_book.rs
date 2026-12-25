//! What a tab's scripts ask of the tape's book: prints recorded so its drops
//! are labelled with every layer off, and the book facts of bars.

use quantick_backpressure::worker::WorkerThreads;
use quantick_orderflow::book_worker::{BarBookAsk, BookCommand};

use super::OrderflowPane;

impl<T: WorkerThreads> OrderflowPane<T> {
    /// State whether a script on the tab reads the book: while it does,
    /// prints are recorded whatever the layers show. The tab says it every
    /// frame; only a change reaches the book worker. No look, tape or frame
    /// reads it, so it skips the commit a setting takes.
    pub fn set_script_demand(&mut self, wanted: bool) {
        if self.config.script_demand == wanted {
            return;
        }
        self.config.script_demand = wanted;
        let config = Box::new(self.config.clone());
        self.worker.send(BookCommand::ApplyVisualConfig(config));
    }

    /// Ask the book worker for bars' facts, answered on the ask's own channel.
    pub fn ask_bar_book(&mut self, ask: BarBookAsk) {
        self.revive_worker();
        self.worker.send(BookCommand::BarBook(ask));
    }

    /// Answer every bar the book worker holds now, as its facts stand.
    pub fn settle_bar_books(&mut self) {
        self.worker.send(BookCommand::SettleBarBooks);
    }
}
