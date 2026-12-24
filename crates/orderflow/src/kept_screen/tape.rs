//! What the tape's half keeps on screen while the two halves have a frame
//! each: its own newest frame, which stands in while the worker owes the next.
//! The bars the pane requested are the [`KeptScreen`]'s, which is the trail's.

use std::sync::Arc;

use super::{CutFrame, KeptScreen, cut_once};
use crate::engine::VisibleOrderflow;

/// The tape's newest frame. See the module docs.
#[derive(Default)]
pub struct KeptTape {
    frame: Option<Arc<VisibleOrderflow>>,
    cut: Option<CutFrame>,
}

impl KeptTape {
    /// Open one paint, after `trail` opened its own: the frame to paint the
    /// tape from, `published` or, while the worker owes one, the newest kept
    /// without its prints, placed on the bars `trail` was asked for. `None`
    /// while the trail's newest frame is the tape's too, whose answer serves
    /// both, and before the first.
    pub fn open_paint(
        &mut self,
        trail: &KeptScreen,
        published: Option<&Arc<VisibleOrderflow>>,
    ) -> Option<Arc<VisibleOrderflow>> {
        if let Some(frame) = published {
            self.frame = Some(Arc::clone(frame));
        }
        let frame = self.frame.as_ref()?;
        if (trail.newest()).is_some_and(|newest| Arc::ptr_eq(newest, frame)) {
            self.cut = None;
            return None;
        }
        let at = (trail.base_of(frame), trail.first_slot + trail.opens.len());
        Some(cut_once(&mut self.cut, frame, at, published.is_some()))
    }
}

#[cfg(test)]
#[path = "tape_tests.rs"]
mod tests;
