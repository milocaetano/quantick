use crate::indicator_session::IndicatorSource;
use quantick_indicators::{
    EvalError, FootprintBar, IndicatorDescriptor, InputSpec, InputValue, ObjectSnapshot,
    PreviewFrame, Rgba8,
};

/// UI-side handle for one indicator slot. The UI allocates these (so it can
/// track an indicator it just requested without waiting for the worker); the
/// worker maps them to the host's own instance ids.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SlotId(pub u64);

/// Commands mirror the host's mutation surface (plan §4.1). Bars travel
/// with their footprint summary; one sent without a footprint reads `na`.
pub enum IndicatorCommand {
    /// Initial history landed: replay it (equivalent to a rebuild).
    Backfilled(Vec<FootprintBar>),
    /// One live bar closed.
    BarClosed(FootprintBar),
    /// Latest forming bar; the newest of a batch wins.
    PartialUpdated { partial: Option<FootprintBar> },
    /// Spec switch / prepended history / source reset: replay from scratch.
    Rebuild(Vec<FootprintBar>, Option<FootprintBar>),
    /// Instantiate `source` behind `slot` and catch it up over history.
    Add {
        slot: SlotId,
        source: IndicatorSource,
    },
    /// Rebind a slot input set: construct anew, replace, replay — the
    /// running instance never observes an input changing mid-stream.
    SetInputs {
        slot: SlotId,
        values: Vec<InputValue>,
        /// The inputs `values` were edited under. A JavaScript slot may run
        /// another version, and takes each value by its input's name; empty,
        /// or any other source, binds by position.
        declared: Vec<InputSpec>,
    },
    /// Replace a slot's source wholesale (hot reload). On a compile error,
    /// or a JavaScript version that throws over this pane's bars, the last
    /// good version keeps running and the UI is told the slot is stale — an
    /// edit with errors must never take a working chart away. A strategy
    /// stops with the error instead: its older rule would pass for the file's.
    Reload {
        slot: SlotId,
        source: IndicatorSource,
    },
    /// Reload using durable overrides as provenance; empty means source defaults.
    ReloadWithInputs {
        slot: SlotId,
        source: IndicatorSource,
        values: Vec<InputValue>,
    },
    /// Lend a slot the last version of its script that ran clean over a
    /// chart's history. It draws, marked stale, only while the slot's file does
    /// not load or fails over this chart's history.
    StandBy { slot: SlotId, good: IndicatorSource },
    /// Drop a slot.
    Remove(SlotId),
}

impl IndicatorCommand {
    /// A hot reload of `slot`: with the slot's saved inputs when it has any,
    /// else from the source's defaults.
    #[must_use]
    pub fn reload(slot: SlotId, source: IndicatorSource, saved: Option<Vec<InputValue>>) -> Self {
        match saved {
            Some(values) => Self::ReloadWithInputs {
                slot,
                source,
                values,
            },
            None => Self::Reload { slot, source },
        }
    }
}

/// What replaying the chart's history said about a slot's file, for the host,
/// which owns the files and the saved settings.
#[derive(Debug, Clone, PartialEq)]
pub enum FileCheck {
    /// This source ran over every bar without a fault.
    RanClean(String),
    /// The file is a strategy: no version of it is kept, nor an older one.
    Strategy,
    /// The file is broken and the source `older` draws. `declared` is what the
    /// file's own inputs are, which its saved values are ordered by; `None`
    /// when it does not load.
    StoodIn {
        older: String,
        declared: Option<Vec<InputSpec>>,
    },
}

/// Delta events back to the UI. Bounded cost per event: only [`Rebuilt`]
/// carries bulk data, and only when history really was recomputed.
///
/// [`Rebuilt`]: IndicatorEvent::Rebuilt
pub enum IndicatorEvent {
    /// Full state of one slot (after add / backfill / rebuild): descriptor
    /// plus every committed plot column.
    Rebuilt {
        slot: SlotId,
        descriptor: IndicatorDescriptor,
        columns: Vec<Vec<f64>>,
        /// The candle paint of each committed bar (`barcolor`), or empty when
        /// this indicator paints nothing — which is every indicator that does
        /// not ask.
        bar_paint: Vec<Option<Rgba8>>,
        /// Committed rows. Carried rather than counted from `columns`: an
        /// indicator whose whole output is candle paint declares no plots, and
        /// there would be no column to count.
        rows: usize,
        /// The values currently bound to the declared inputs (defaults on
        /// first load) — what the settings dialog opens with.
        inputs: Vec<InputValue>,
        /// The failed-reload errors, when the running version is older than
        /// the file on disk. Carried on every rebuild because the worker owns
        /// this flag: the UI mirrors it rather than guessing, so an unrelated
        /// rebuild (scrolling back to prepend history, a source reset) cannot
        /// quietly clear an amber dot while the stale code is still running.
        stale: Option<String>,
    },
    /// One committed row (one closed bar) for one slot, with the candle paint
    /// that bar asked for (`None`: none).
    Appended {
        slot: SlotId,
        row: Vec<f64>,
        paint: Option<Rgba8>,
    },
    /// Latest forming-bar frame for one slot (`None`: partial vanished).
    Preview {
        slot: SlotId,
        frame: Option<PreviewFrame>,
    },
    /// The slot's indicator failed and is disabled until rebuilt/replaced.
    Error { slot: SlotId, error: EvalError },
    /// The full retained draw-object set of one slot (bounded by the
    /// 500-per-kind caps; published only when its revision moved).
    Objects {
        slot: SlotId,
        objects: ObjectSnapshot,
    },
    /// A hot reload failed to compile or run; the previous version keeps running
    /// ("stale — edit has errors").
    ReloadFailed { slot: SlotId, message: String },
    /// The order-flow data kinds the slot reads, sent after a [`Rebuilt`]
    /// when they changed, so the pane builds only the data some script names.
    ///
    /// [`Rebuilt`]: IndicatorEvent::Rebuilt
    Reads {
        slot: SlotId,
        kinds: Vec<&'static str>,
    },
    /// What replaying the history said about the slot's file: once per load.
    Checked { slot: SlotId, check: FileCheck },
}

/// The superseding rule for commands parked behind a full queue: `newer`
/// folds into `older`, the last parked command, only where the worker would
/// have produced the same result from the pair. Anything else keeps its
/// place (`Some(newer)`).
///
/// - Forming-bar updates: the newer replaces the older, the batch loop's own
///   rule.
/// - Input sets for the same slot: the newer replaces the older, which the
///   batch loop would have skipped during batch preparation.
/// - A replay from scratch (`Backfilled`, `Rebuild`) followed by another: the
///   newer replays everything the older would have.
pub fn fold_parked(
    older: &mut IndicatorCommand,
    newer: IndicatorCommand,
) -> Option<IndicatorCommand> {
    match (&mut *older, newer) {
        (
            older @ IndicatorCommand::PartialUpdated { .. },
            newer @ IndicatorCommand::PartialUpdated { .. },
        ) => {
            *older = newer;
            None
        }
        (
            IndicatorCommand::SetInputs {
                slot,
                values,
                declared,
            },
            IndicatorCommand::SetInputs {
                slot: next_slot,
                values: next_values,
                declared: next_declared,
            },
        ) if *slot == next_slot => {
            *values = next_values;
            *declared = next_declared;
            None
        }
        (
            IndicatorCommand::Backfilled(_) | IndicatorCommand::Rebuild(..),
            replay @ (IndicatorCommand::Backfilled(_) | IndicatorCommand::Rebuild(..)),
        ) => {
            *older = replay;
            None
        }
        (_, newer) => Some(newer),
    }
}

/// The two events that show a source that never loaded as a slot: an empty
/// descriptor under `title`, then `message` as its error. The worker sends
/// them for a source that does not build; the UI thread sends them for a
/// script it could not read, so a failed add still takes its slot and the
/// layout's entry indices stay aligned with the pane's slots.
pub fn unloaded_script_events(slot: SlotId, title: String, message: String) -> [IndicatorEvent; 2] {
    [
        IndicatorEvent::Rebuilt {
            slot,
            descriptor: IndicatorDescriptor {
                title,
                short_title: None,
                overlay: false,
                plots: Vec::new(),
                fills: Vec::new(),
                inputs: Vec::new(),
            },
            columns: Vec::new(),
            bar_paint: Vec::new(),
            rows: 0,
            inputs: Vec::new(),
            stale: None,
        },
        IndicatorEvent::Error {
            slot,
            error: EvalError {
                bar_index: 0,
                message,
            },
        },
    ]
}
