//! What one heatmap config change commits, and the UI's mirror of the capture bucket.
//!
//! [`ConfigCommit::between`] decides what a change asks of the pane's tape and of the worker;
//! [`CaptureGrouping`] holds the bucket the engine last chose, a change staged until the feed
//! accepts its restart, and the panel's edit buffer. Both decide only: the host sends the
//! [`BookCommand`](super::BookCommand)s their answers name.

use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive as _;

use crate::HeatmapConfig;

/// What a config change does to the capture bucket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupingStep {
    /// The bucket did not move.
    Kept,
    /// Capture is off, so the worker regroups to this bucket now.
    Now(Decimal),
    /// Capture is recording. Stage the bucket: visual changes apply now, the destructive grouping
    /// reset only after the feed accepts the restart command; `previous` is the rollback.
    Staged { previous: Decimal },
}

/// What one config change commits beside the visual config every change sends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConfigCommit {
    /// The tape's grouping moved, so its retained memory starts over.
    pub regroups_tape: bool,
    /// The native tape or the volume dots switched, so it starts a new epoch, the one drawn
    /// staying until the worker answers for it.
    pub restarts_tape: bool,
    pub grouping: GroupingStep,
}

impl ConfigCommit {
    /// The commit from `before` to `after`; `None` when nothing changed.
    #[must_use]
    pub fn between(before: &HeatmapConfig, after: &HeatmapConfig) -> Option<Self> {
        if after == before {
            return None;
        }
        let grouping = if after.price_grouping == before.price_grouping {
            GroupingStep::Kept
        } else if after.enabled {
            GroupingStep::Staged {
                previous: before.price_grouping,
            }
        } else {
            GroupingStep::Now(after.price_grouping)
        };
        Some(Self {
            // Explicit display changes begin a new epoch; advancing the clock,
            // changing book generations, following prices or resizing the lane
            // never clears it.
            regroups_tape: !after.same_tape_grouping(before),
            restarts_tape: after.native_tape() != before.native_tape()
                || after.volume_dots.enabled != before.volume_dots.enabled,
            grouping,
        })
    }
}

/// The UI's mirror of the capture bucket: what the engine chose last, a change staged until the
/// feed answers, and the settings panel's edit buffer.
#[derive(Debug, Clone, PartialEq)]
pub struct CaptureGrouping {
    /// Engine bucket last adopted into the mirror, to detect auto-base moves.
    last_seen: Decimal,
    /// The bucket a staged change rolls back to, while the feed has not answered.
    staged_previous: Option<Decimal>,
    /// The panel's edit buffer for the bucket.
    draft: f64,
}

impl CaptureGrouping {
    #[must_use]
    pub fn new(base: Decimal) -> Self {
        Self {
            last_seen: base,
            staged_previous: None,
            draft: base.to_f64().unwrap_or(0.01),
        }
    }

    /// Take an engine-chosen bucket into `config` and the draft.
    pub fn adopt(&mut self, base: Decimal, config: &mut HeatmapConfig) {
        if base != self.last_seen {
            self.last_seen = base;
            // The engine auto-sized the capture bucket from live data; adopt
            // it unless the user has a competing change staged.
            if self.staged_previous.is_none() {
                config.price_grouping = base;
                self.follow(base);
            }
        }
    }

    /// Point the draft at `grouping`, keeping it when the bucket has no `f64`.
    pub fn follow(&mut self, grouping: Decimal) {
        self.draft = grouping.to_f64().unwrap_or(self.draft);
    }

    /// Record what [`ConfigCommit::grouping`] decided. A second stage overwrites the first.
    pub fn take(&mut self, step: GroupingStep) {
        match step {
            GroupingStep::Kept => {}
            GroupingStep::Now(grouping) => self.last_seen = grouping,
            GroupingStep::Staged { previous } => self.staged_previous = Some(previous),
        }
    }

    /// The feed accepted the restart: the staged bucket in `config` becomes the seen one and is
    /// the bucket the worker must regroup to. `None` when nothing was staged.
    pub fn accept(&mut self, config: &HeatmapConfig) -> Option<Decimal> {
        self.staged_previous.take()?;
        self.last_seen = config.price_grouping;
        Some(config.price_grouping)
    }

    /// The restart could not be queued: roll `config` and the draft back. The engine never saw
    /// the change. Returns `(previous, requested)`, or `None` when nothing was staged.
    pub fn reject(&mut self, config: &mut HeatmapConfig) -> Option<(Decimal, Decimal)> {
        let previous = self.staged_previous.take()?;
        let requested = config.price_grouping;
        config.price_grouping = previous;
        self.follow(previous);
        Some((previous, requested))
    }

    /// Another market: a staged change no longer applies.
    pub fn forget_staged(&mut self) {
        self.staged_previous = None;
    }

    #[must_use]
    pub fn draft(&self) -> f64 {
        self.draft
    }

    pub fn draft_mut(&mut self) -> &mut f64 {
        &mut self.draft
    }
}
