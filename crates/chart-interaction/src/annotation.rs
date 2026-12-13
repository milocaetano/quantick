//! Annotation coordinates are resolved completely before a caller mutates a store.
//! A supplied reference opts into exact slot identity; legacy time-only requests
//! retain their original lookup rule. The caller implements a read-only series port.

use crate::quick_range::{Anchor, RangeContext};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChartReference {
    pub pane_id: u64,
    pub revision: u64,
    pub layout_id: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InputAnchor {
    pub bar: Option<f32>,
    pub price: f64,
    pub time_ms: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResolvedAnchor {
    pub point: Anchor,
    pub slot: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    AnchorCount { expected: usize, actual: usize },
    DraftInProgress,
    InvalidPrice,
    InvalidBar,
    MissingCoordinate,
    NoBars,
    NoCoveringBar,
    StaleReference,
    AnchorMismatch,
}

impl Refusal {
    /// The session, not the request, is at fault: the same call may succeed later.
    #[must_use]
    pub fn is_unavailable(self) -> bool {
        matches!(
            self,
            Self::DraftInProgress | Self::StaleReference | Self::NoBars
        )
    }

    /// The English an operator reads; every wire version answers one mistake with it.
    #[must_use]
    pub fn message(self) -> String {
        match self {
            Self::AnchorCount { expected, actual } => {
                format!("annotation takes exactly {expected} anchor(s), not {actual}")
            }
            Self::DraftInProgress => "the trader is drawing on that pane right now; an annotation would land in their unfinished object".into(),
            Self::InvalidPrice => "an anchor price is not a finite decimal".into(),
            Self::InvalidBar => "an anchor bar_position is not a non-negative chart slot".into(),
            Self::MissingCoordinate => "an anchor names neither a market time nor a bar_position".into(),
            Self::NoBars => "that chart has no bars yet, so an anchor has nothing to land on".into(),
            Self::NoCoveringBar => "no bar on that chart covers the anchor time".into(),
            Self::StaleReference => "the range belongs to a different pane, layout or series revision; draw the range again".into(),
            Self::AnchorMismatch => "an anchor's bar_position and time_unix_ms name different bars on that chart".into(),
        }
    }

    /// What the operator does next, where the message alone does not say.
    #[must_use]
    pub fn next_step(self) -> Option<&'static str> {
        match self {
            Self::InvalidBar => Some(
                "Read a bar_position from chart.window.read (a bar's centre is its slot + 0.5), or drop chart_reference and anchor by time_unix_ms.",
            ),
            Self::MissingCoordinate => Some(
                "Give each anchor a bar's open_time_unix_ms from chart.window.read, or a bar_position for space past the newest bar.",
            ),
            Self::NoCoveringBar => Some(
                "Read a bar's open_time_unix_ms from chart.window.read or the cursor, and anchor to that.",
            ),
            Self::AnchorMismatch => Some(
                "Read the bar again from chart.window.read and send its bar_position with its own open_time_unix_ms; a bar_position past the newest bar carries no time.",
            ),
            _ => None,
        }
    }
}

pub trait Series {
    fn context(&self) -> RangeContext;
    fn slots(&self) -> usize;
    fn slot_at_time(&self, time_ms: i64) -> Option<usize>;
    fn open_time(&self, slot: usize) -> Option<i64>;
    fn time_at_position(&self, bar: f32) -> Option<i64>;
    fn draft_in_progress(&self) -> bool;
}

/// Canonical chart slot: the interval closes at `slot + 0.5`, so both a
/// candle centre and a stored right-edge anchor name the same bar. Future
/// slots remain valid coordinates; callers decide whether data exists there.
#[must_use]
pub fn slot_at_position(bar: f32) -> Option<usize> {
    if !bar.is_finite() {
        return None;
    }
    let slot = (bar - 0.5).ceil();
    (slot >= 0.0).then_some(slot as usize)
}

/// One anchor per horizontal level of a two-anchor range, each at the
/// earlier bar so the lines start where the range does.
pub fn horizontal_level_anchors(
    anchors: [ResolvedAnchor; 2],
) -> impl Iterator<Item = ResolvedAnchor> {
    let left = anchors[usize::from(anchors[1].point.bar < anchors[0].point.bar)];
    let levels = crate::quick_range::horizontal_levels(anchors.map(|anchor| anchor.point));
    levels.into_prices().map(move |price| ResolvedAnchor {
        point: Anchor {
            price,
            ..left.point
        },
        ..left
    })
}

/// Rare operation: at most three anchors. No drawing-store callback is accepted,
/// so a failure at the last anchor cannot leave a partially installed drawing.
pub fn resolve(
    series: &impl Series,
    input: &[InputAnchor],
    reference: Option<ChartReference>,
    required: usize,
) -> Result<Vec<ResolvedAnchor>, Refusal> {
    if input.len() != required || !(1..=3).contains(&required) {
        return Err(Refusal::AnchorCount {
            expected: required,
            actual: input.len(),
        });
    }
    if series.draft_in_progress() {
        return Err(Refusal::DraftInProgress);
    }
    if let Some(reference) = reference {
        let context = series.context();
        if reference.pane_id != context.owner.pane
            || reference.revision != context.revision
            || reference.layout_id != context.owner.layout
        {
            return Err(Refusal::StaleReference);
        }
    }
    input
        .iter()
        .map(|anchor| resolve_anchor(series, *anchor, reference.is_some()))
        .collect()
}

/// Whether `time_ms` is an estimate for future space: past the newest bar
/// of a series with no clock there (tick, volume, renko), any time later
/// than the newest bar's open is a pace projected by whoever sent it. The
/// bar decides where the anchor lands and the time is dropped, so the pane
/// names its own projection; a time chart's exact clock still has to match.
fn projected_past_end(
    series: &impl Series,
    slot: usize,
    exact: Option<i64>,
    time: Option<i64>,
) -> bool {
    let newest = series.slots().checked_sub(1);
    let newest_open = newest.and_then(|newest| series.open_time(newest));
    slot >= series.slots()
        && exact.is_none()
        && time.is_some_and(|time| newest_open.is_none_or(|open| time > open))
}

fn resolve_anchor(
    series: &impl Series,
    input: InputAnchor,
    exact: bool,
) -> Result<ResolvedAnchor, Refusal> {
    if !input.price.is_finite() {
        return Err(Refusal::InvalidPrice);
    }
    if (exact || input.time_ms.is_none())
        && input
            .bar
            .is_some_and(|bar| !bar.is_finite() || bar < 0.0 || bar as f64 >= usize::MAX as f64)
    {
        return Err(Refusal::InvalidBar);
    }
    if exact {
        let bar = input.bar.ok_or(Refusal::MissingCoordinate)?;
        let slot = slot_at_position(bar).ok_or(Refusal::InvalidBar)?;
        let exact_time = series.time_at_position(bar);
        let projected = projected_past_end(series, slot, exact_time, input.time_ms);
        if exact_time != input.time_ms && !projected {
            return Err(Refusal::AnchorMismatch);
        }
        if slot < series.slots() && input.time_ms.is_none() {
            return Err(Refusal::AnchorMismatch);
        }
        return Ok(ResolvedAnchor {
            point: Anchor {
                bar,
                price: input.price,
                time_ms: input.time_ms.filter(|_| !projected),
            },
            slot: (slot < series.slots()).then_some(slot),
        });
    }
    if let Some(time_ms) = input.time_ms {
        if series.slots() == 0 {
            return Err(Refusal::NoBars);
        }
        let slot = series.slot_at_time(time_ms).ok_or(Refusal::NoCoveringBar)?;
        let resolved_time = series.open_time(slot).unwrap_or(time_ms);
        Ok(ResolvedAnchor {
            point: Anchor {
                bar: slot as f32 + 0.5,
                price: input.price,
                time_ms: Some(resolved_time),
            },
            slot: Some(slot),
        })
    } else {
        Ok(ResolvedAnchor {
            point: Anchor {
                bar: input.bar.ok_or(Refusal::MissingCoordinate)?,
                price: input.price,
                time_ms: None,
            },
            slot: None,
        })
    }
}

#[cfg(test)]
#[path = "annotation_tests.rs"]
mod annotation_tests;
