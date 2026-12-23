//! A live half answered by the last one built when nothing but the lane's
//! clock, and perhaps the price axis, moved. The native tape's clock runs on
//! every frame between depth updates, and building the whole live half again
//! for it was most of the worker's live time.
//!
//! Every band, gap, reduction and line of a frame is placed in market time on
//! its lane window ([`crate::projection::HeatmapProjection::lane_ms`]), and
//! the painter moves them onto the clock it paints
//! ([`crate::projection::MarketTransform`]), carrying the book that reached
//! the frame's live edge on to NOW
//! ([`crate::projection::MarketTransform::carrying_to_now`]). A later clock
//! therefore asks for the frame already built, as long as the book's carry
//! is the same at both edges ([`carry_state`]): no band is born or ends
//! between them. One difference is documented rather than rebuilt: past the
//! cell cap the kept set is the earlier edge's, so a band the cap dropped
//! there stays dropped, even where a kept one left the window, until the
//! next build — at the next depth update, or [`LANE_SLIDE_MAX_MS`] at most.
use std::sync::Arc;

use super::{LiveKey, Stopwatch};
use crate::duty_cycle::DutyStage;
use crate::engine::{BookEngine, ProjectionRequest, VisibleOrderflow};
use crate::projection::carry_state;
use crate::{BarTimeline, LiveEdge, SettledProjection, VolumeDots};

/// The farthest the clock may run past the edge a frame was built at before
/// a build answers. A quiet book is built again at least this often, so the
/// cap's kept set, the lead's reach and the sealed tape never trail the clock
/// by more.
pub(super) const LANE_SLIDE_MAX_MS: i64 = 1_000;

/// The live half last built, which a later clock reuses: the edge and the
/// axis it was built at.
#[derive(Clone)]
pub(in crate::engine) struct SlideBase {
    now_ms: i64,
    price_range: (f64, f64),
    frame: Arc<VisibleOrderflow>,
}

impl SlideBase {
    /// `frame`, just built for `request`; `None` when it follows no live edge.
    pub(super) fn of(frame: &Arc<VisibleOrderflow>, request: &ProjectionRequest) -> Option<Self> {
        Some(Self {
            now_ms: frame.live_edge?.now_ms,
            price_range: request.price_range,
            frame: Arc::clone(frame),
        })
    }
}

/// What a slide is asked for: the request's key and what the request
/// resolved to.
pub(super) struct SlideAsk<'a> {
    pub key: &'a LiveKey,
    pub settled: &'a Arc<SettledProjection>,
    pub timeline: &'a BarTimeline,
    pub edge: Option<LiveEdge>,
    pub dots: Option<&'a VolumeDots>,
    /// Whether a tape held in the past is drawn.
    pub held: bool,
}

impl BookEngine {
    /// The last live half built, for `ask` on a later clock, its dots sized
    /// on the axis asked for; `None` when a build must answer: anything but
    /// the clock and the axis moved, the clock went back or ran past
    /// [`LANE_SLIDE_MAX_MS`], a held tape draws, the built frame holds live
    /// marks placed on its own clock, or the book's carry differs at the two
    /// edges ([`carry_state`]).
    pub(super) fn slide_live(
        &mut self,
        ask: &SlideAsk<'_>,
        clock: &mut Stopwatch<'_>,
    ) -> Option<Arc<VisibleOrderflow>> {
        let edge = ask.edge?;
        if ask.key.tape_end_ms.is_some() || ask.held {
            return None;
        }
        let cache = self.settled_cache.half.as_ref()?;
        let base = cache.slide_base.as_ref()?;
        let slides = Arc::ptr_eq(&cache.settled, ask.settled)
            && cache.live_key.as_ref()?.slides_to(ask.key)
            && (1..=LANE_SLIDE_MAX_MS).contains(&(edge.now_ms - base.now_ms))
            && base.frame.slot_count == ask.timeline.region_count()
            && !base
                .frame
                .projection
                .aggressions
                .iter()
                .any(|mark| mark.live)
            && carry_state(&self.history, base.now_ms) == carry_state(&self.history, edge.now_ms);
        if !slides {
            return None;
        }
        let started = clock.start();
        let price_range = ask.key.request.price_range;
        let frame = if price_range == base.price_range {
            Arc::clone(&base.frame)
        } else {
            Arc::new(VisibleOrderflow {
                volume_dots: ask.dots.map(|dots| dots.scale(&self.config, price_range)),
                ..VisibleOrderflow::clone(&base.frame)
            })
        };
        clock.charge(&mut self.rebuilds.duty, DutyStage::Live, started);
        self.rebuilds.lane_slides = self.rebuilds.lane_slides.saturating_add(1);
        self.last_frame = Some(Arc::clone(&frame));
        Some(frame)
    }
}
