//! The pane's two sides over one history. While both ask for the same thing
//! one projection answers them. Once they ask for different price ranges the
//! trail keeps its own rows, cache and last frame, so neither side's request
//! coarsens or evicts what the other shows.
use std::sync::Arc;

use super::live_tape::forget_current_book;
use super::past_tape::ViewAsk;
use super::project::SettledCache;
use super::{BookEngine, SideRequests, VisibleOrderflow};
use crate::rebuild_cause::Invalidation;

/// What the trail's requests keep between them while it stands apart. Its
/// view holds no past tape: that one is the tape's.
pub(super) struct TrailState {
    settled_cache: SettledCache,
    last_frame: Option<Arc<VisibleOrderflow>>,
    view: ViewAsk,
    invalidated: Option<Invalidation>,
}

impl TrailState {
    /// Trade places with the engine's own state.
    fn swap(&mut self, engine: &mut BookEngine) {
        use std::mem::swap;
        swap(&mut self.settled_cache, &mut engine.settled_cache);
        swap(&mut self.last_frame, &mut engine.last_frame);
        swap(&mut self.view, &mut engine.view);
        let parked = std::mem::replace(&mut self.invalidated, engine.rebuilds.take_invalidation());
        if let Some(cause) = parked {
            engine.rebuilds.note_invalidation(cause);
        }
    }

    /// [`BookEngine::invalidate_projection`] of the trail's half.
    pub(super) fn invalidate(&mut self, cause: Invalidation) {
        self.settled_cache.drop_half();
        self.invalidated = Some(cause);
        forget_current_book(self.last_frame.as_mut());
    }
}

impl BookEngine {
    /// Take the sides the view shows and what each asks for: the published
    /// ladder clips to the prices they cover together, and the trail stands
    /// apart from the first request that differs from the tape's until one
    /// of them is hidden. It starts from the frame both showed, and the side
    /// left alone keeps its own, so no change of sides blanks one.
    pub fn open_sides(&mut self, asked: &SideRequests) {
        if let Some(range) = asked.price_range() {
            self.note_price_window(range);
        }
        match (&asked.trail, &asked.tape) {
            (Some(trail), Some(tape)) if self.trail.is_none() && trail != tape => {
                self.trail = Some(Box::new(TrailState {
                    settled_cache: SettledCache {
                        half: self.settled_cache.half.clone(),
                        rows: self.settled_cache.rows,
                        ..SettledCache::default()
                    },
                    last_frame: self.last_frame.clone(),
                    view: ViewAsk::default(),
                    invalidated: None,
                }));
            }
            (Some(_), None) => {
                if let Some(trail) = self.trail.take() {
                    self.settled_cache = trail.settled_cache;
                    self.last_frame = trail.last_frame;
                }
            }
            (None, Some(_)) => self.trail = None,
            _ => {}
        }
    }

    /// Run `turn` on the trail's own state; `None` while it has none and the
    /// tape's frame answers it.
    pub fn on_trail<R>(&mut self, turn: impl FnOnce(&mut Self) -> R) -> Option<R> {
        let mut trail = self.trail.take()?;
        trail.swap(self);
        let result = turn(self);
        trail.swap(self);
        self.trail = Some(trail);
        Some(result)
    }

    /// Release both sides' frames: nothing they were built from stands.
    pub(super) fn drop_frames(&mut self) {
        self.last_frame = None;
        self.trail = None;
        (self.settled_cache.half, self.settled_cache.outgoing) = (None, None);
    }

    /// Whether the trail, standing apart, has book to read.
    pub(super) fn trail_reads(&self) -> bool {
        (self.trail.as_ref()).is_some_and(|trail| trail.settled_cache.reading.is_some())
    }

    /// The trail's last frame while it stands apart.
    pub(super) fn trail_frame(&self) -> Option<Arc<VisibleOrderflow>> {
        self.trail.as_ref()?.last_frame.clone()
    }
}
