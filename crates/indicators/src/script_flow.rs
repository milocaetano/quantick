//! The order-flow data a script names in `indicator(title, { data: [...] })`.
//!
//! Each kind of data docks as one file under `script_flow/` and one line in
//! [`KINDS`]: its name, the globals it sets, and how it writes them for one
//! bar from that bar's [`BarFlow`]. A script gets only the kinds it names,
//! and only for the bar being run: past bars are never resent, so a script
//! keeps what it needs in `state`.
//!
//! Unknown is never zero: a kind that has nothing for a bar writes `null`
//! and says why.

use serde_json::{Map, Value};

pub(crate) mod book;
mod events;
mod footprint;
mod prints;

pub use book::{
    Book, BookDrop, BookGap, BookLevel, BookSnapshot, BookState, DropEvidence, GapReason,
    MAX_KEPT_BOOK_BYTES, ScriptBook,
};
pub(crate) use events::budget;
pub use events::{BookEvent, BookEventKind, BookEvents, EventsMissing};
pub use footprint::{Footprint, FootprintMissing, FootprintRows, MAX_FOOTPRINT_ROWS};
pub use prints::{BarPrints, MAX_PRINTS, Prints, PrintsMissing, touches_gap};

/// The most order-flow JSON one call to the script carries. The host runs
/// fewer bars per call to stay under it; the data itself is never cut. A
/// script's 4 MB heap holds a call's numbers several times over their JSON
/// size: a full batch of full ladders, about 600 KB, did not fit in one call.
pub const MAX_CALL_BYTES: usize = 128 * 1024;

/// What one bar carries for scripts beyond its series: one field per source
/// the kinds read.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BarFlow {
    /// The bar's own footprint ladder, or why it has none.
    pub footprint: Footprint,
    /// The bar's own prints, or why it has none.
    pub prints: Prints,
    /// Whether the trade timeline has a feed gap inside the bar; `None`
    /// where the timeline is not known.
    pub gap: Option<bool>,
    /// The book facts of the bar's time span, or why it has none.
    pub book: Book,
}

/// One kind of order-flow data a script may name.
pub(crate) struct Kind {
    /// The name a script gives in `data`.
    pub name: &'static str,
    /// Every global this kind sets, each at its value for a bar with no data.
    pub empty: fn(&mut Map<String, Value>),
    /// This kind's globals for one bar.
    pub write: fn(&BarFlow, &mut Map<String, Value>),
    /// Drop this kind's data from a bar the host keeps while no script
    /// reads it; `None` for a kind that costs nothing to keep.
    pub forget: Option<fn(&mut BarFlow)>,
}

/// Every kind a script may name, in the order their globals are written:
/// `events` fills a field of `book`.
pub(crate) const KINDS: [&Kind; 4] = [&footprint::KIND, &prints::KIND, &book::KIND, &events::KIND];

/// `flow` as the host keeps it: without the data of a kind no script
/// `reads`. A script added later reads that kind as not given on those bars.
pub(crate) fn kept(flow: &mut BarFlow, reads: impl Fn(&str) -> bool) {
    for kind in KINDS {
        if let Some(forget) = kind.forget
            && !reads(kind.name)
        {
            forget(flow);
        }
    }
}

/// The name of every kind a script may name.
pub fn kind_names() -> impl Iterator<Item = &'static str> {
    KINDS.into_iter().map(|kind| kind.name)
}

/// The kind named `name`.
pub(crate) fn kind(name: &str) -> Option<&'static Kind> {
    KINDS.into_iter().find(|kind| kind.name == name)
}

/// Every kind's globals at their empty values, by kind name: what the
/// prelude defines on load, and what the declaring run reads.
pub(crate) fn catalogue() -> Value {
    let kinds = KINDS.into_iter().map(|kind| {
        let mut globals = Map::new();
        (kind.empty)(&mut globals);
        (kind.name.to_owned(), Value::Object(globals))
    });
    Value::Object(kinds.collect())
}

/// The globals `kinds` set for one bar.
pub(crate) fn bar_json(kinds: &[&Kind], flow: &BarFlow) -> Value {
    let mut globals = Map::new();
    for kind in kinds {
        (kind.write)(flow, &mut globals);
    }
    Value::Object(globals)
}

/// How many bytes `value` takes as JSON text.
pub(crate) fn json_bytes(value: &Value) -> usize {
    struct Count(usize);
    impl std::io::Write for Count {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0 += bytes.len();
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut count = Count(0);
    // Writing into a counter cannot fail.
    let _ = serde_json::to_writer(&mut count, value);
    count.0
}
