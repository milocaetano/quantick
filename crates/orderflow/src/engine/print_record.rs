//! Whether the history records prints, kept in step with
//! [`HeatmapConfig::records_prints`](crate::HeatmapConfig::records_prints)
//! by event time, so a book read knows where no print is not no trade.
//!
//! Contract: while prints are not recorded the history holds an open print
//! gap ([`PRINTS_OFF`]). It opens just past the newest recorded print when
//! recording stops, or at the first book event while it is off; it closes at
//! the first live print recorded again. Each stream arrives in its own time
//! order, so every print dropped meanwhile is stamped at or before that one.

use quantick_engine::Trade;
use quantick_orderflow_core::flow_read::FlowRead;
use quantick_orderflow_core::history::PRINTS_OFF;

use super::BookEngine;

impl BookEngine {
    /// Record a live print, recording prints again first if they had stopped.
    pub fn record_trade(&mut self, trade: &Trade) {
        if self.config.records_prints() && !self.history.is_recording_prints() {
            self.history.resume_print_recording(trade.timestamp_ms);
        }
        self.record_print(trade);
    }

    /// Record a backfilled print: an older one, which never says that
    /// recording resumed.
    pub fn record_history_trade(&mut self, trade: &Trade) {
        self.record_print(trade);
    }

    /// Open the print gap a book event at `at_ms` finds while prints are off.
    pub(super) fn note_print_record_at(&mut self, at_ms: i64) {
        if !self.config.records_prints() && self.history.is_recording_prints() {
            self.history.stop_print_recording(at_ms, PRINTS_OFF);
        }
    }

    /// Recording just stopped: the gap opens past the newest print, or at the
    /// book's newest instant before any print; with neither, the next book
    /// event opens it.
    pub(super) fn sync_print_record(&mut self) {
        let newest = (self
            .history
            .latest_print_ms()
            .map(|at| at.saturating_add(1)))
        .or(self.history.latest_book_ms());
        if let Some(at) = newest {
            self.note_print_record_at(at);
        }
    }

    /// The book's latest event time.
    #[must_use]
    pub fn book_clock_ms(&self) -> Option<i64> {
        self.history.latest_book_ms()
    }

    /// The newer of the two streams' latest event times.
    #[must_use]
    pub fn newest_stream_ms(&self) -> Option<i64> {
        self.history
            .latest_book_ms()
            .max(self.history.latest_print_ms())
    }

    /// The history as a bar's book is read from ([`FlowRead`]).
    #[must_use]
    pub fn flow_read(&self) -> &dyn FlowRead {
        &self.history
    }
}
