//! Each rebuild's cause, read off the cache it replaces at the point the
//! projection decides to rebuild ([`crate::rebuild_cause`] owns the codes),
//! and the `HEATMAP_SETTLED_REBUILT` journal line every settled rebuild writes.

use super::{LiveKey, ProjectionCache, ProjectionLayout};
use crate::projection::HeatBlockStats;
use crate::rebuild_cause::{Invalidation, LiveCause, RequestPart, SettledCause};

/// The keys a request asks the settled half for.
pub(super) struct SettledAsk<'a> {
    pub layout: &'a ProjectionLayout,
    pub dot_rungs: Option<i64>,
    pub seam_ms: Option<i64>,
    pub timeline_revision: u64,
}

impl ProjectionCache {
    /// Why the settled half is rebuilt for `ask` instead of `cache` reused;
    /// `invalidated` is what dropped the cache, when nothing is cached.
    pub(super) fn settled_cause(
        cache: Option<&Self>,
        invalidated: Option<Invalidation>,
        ask: &SettledAsk<'_>,
    ) -> SettledCause {
        let Some(cache) = cache else {
            return invalidated.map_or(SettledCause::First, SettledCause::Invalidated);
        };
        if let Some(part) = cache.layout.changed_part(ask.layout) {
            SettledCause::Layout(part)
        } else if cache.dot_rungs != ask.dot_rungs {
            SettledCause::DotRungs
        } else if cache.seam_ms != ask.seam_ms {
            SettledCause::Seam
        } else if cache.timeline_revision != ask.timeline_revision {
            SettledCause::Timeline
        } else {
            SettledCause::NewData
        }
    }

    /// Why the live half is rebuilt for `key` over this cache: `fresh` when
    /// the settled half was just rebuilt, `framed` when a frame exists to reuse.
    pub(super) fn live_cause(
        cache: Option<&Self>,
        key: &LiveKey,
        fresh: bool,
        framed: bool,
    ) -> LiveCause {
        match cache.and_then(|cache| cache.live_key.as_ref()) {
            _ if fresh => LiveCause::SettledRebuilt,
            _ if !framed => LiveCause::First,
            None => LiveCause::First,
            Some(old) if old.settled_revision != key.settled_revision => LiveCause::NewData,
            // A wheel notch or a divider drag over the tape.
            Some(old) if old.config != key.config => {
                if old.config.same_but_tape_navigation(&key.config) {
                    LiveCause::TapeWindow
                } else {
                    LiveCause::Config
                }
            }
            Some(old) if old.tape_end_ms.is_some() != key.tape_end_ms.is_some() => {
                LiveCause::TapeEnd
            }
            Some(old) => RequestPart::changed(&old.request, &key.request)
                .map_or(LiveCause::First, LiveCause::Request),
        }
    }
}

/// Journal a settled rebuild of `symbol` just built.
/// `blocks` is the heat-block work this build did: closed bars whose heat
/// it swept or whose marks it settled again, and blocks it built
/// ([`HeatBlockStats`]).
pub(super) fn journal_settled(
    symbol: &str,
    cause: SettledCause,
    projection_ms: f32,
    cells: usize,
    blocks: HeatBlockStats,
) {
    tracing::info!(
        target: "quantick::app",
        schema_version = 1_u8,
        event_code = "HEATMAP_SETTLED_REBUILT",
        symbol,
        cause = %cause,
        projection_ms,
        cells,
        closed_bars_swept = blocks.closed_bars_swept,
        blocks_built = blocks.blocks_built,
        closed_mark_bars = blocks.closed_mark_bars,
        mark_blocks_built = blocks.mark_blocks_built,
        settled_prints_walked = blocks.settled_prints_walked,
        runs_swept = blocks.runs_swept,
        pieces_read = blocks.pieces_read,
        open_bar_reads = blocks.open_bar_reads,
        open_bar_cause = blocks.open_bar_cause,
        action = "observe",
        "settled order-flow projection rebuilt"
    );
}
