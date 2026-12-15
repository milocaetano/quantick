//! The context stack as the tab addresses it. Its height rules, folds and
//! boundary operation are `quantick_workspace::canvas_layout::stack`'s; the
//! window draws the column.

use std::fmt::Debug;

use quantick_workspace::canvas::CanvasRect;
use quantick_workspace::canvas_layout::{
    ContextPairResult, ContextResizeError, ContextStack, ResizeContextPair, StackFrame,
};
use quantick_workspace::canvas_layout::{PaneKind, PaneWidth, STRIP_HEIGHT, split};

use super::layout::TabCanvas;
use crate::pane_stack::StackPane;

/// Record the stack as drawn at `column` holding `panes`, reusing the
/// frame's storage; `None` when the column is not drawn.
pub fn show_stack<P: StackPane>(stack: &mut ContextStack, column: Option<CanvasRect>, panes: &[P]) {
    let Some(column) = column else {
        stack.frame = None;
        return;
    };
    let pane_ids = Vec::new();
    let frame = stack.frame.get_or_insert(StackFrame { column, pane_ids });
    frame.column = column;
    frame.pane_ids.clear();
    frame
        .pane_ids
        .extend(panes.iter().map(|pane| pane.core().id));
}

impl TabCanvas {
    /// Fold the upper or the lower of two stacked charts, as a launch hook asks.
    #[cfg(any(feature = "scenario-harness", feature = "test-support", test))]
    pub fn fold_context_pane(&mut self, upper: bool) {
        self.on_stack(|stack| stack.fold_one(upper));
    }

    /// The context column the last frame drew and the heights of the charts
    /// it stacks, when it stacks two or more of `time_panes` as they stand
    /// now. Old layouts and reordered or replaced panes cannot lend their
    /// geometry to an action.
    pub fn context_column<P: StackPane>(
        &self,
        time_panes: &[P],
    ) -> Option<(CanvasRect, &[PaneWidth])> {
        let frame = self.context_stack.frame.as_ref()?;
        let kinds = self.layout.kinds().iter();
        let count = kinds.filter(|kind| **kind == PaneKind::Time).count();
        let count = count.min(time_panes.len());
        let mut ids = frame.pane_ids.iter().zip(time_panes);
        let same = count == frame.pane_ids.len() && ids.all(|(id, pane)| *id == pane.core().id);
        if !self.shows_context_charts(time_panes.len())
            || count < 2
            || !same
            || frame.column.h <= 0.0
        {
            return None;
        }
        Some((frame.column, &self.context_stack.heights[..count]))
    }

    /// Pointer and admitted remote callers share this operation and its
    /// floors; `actor` names who asked, for the log.
    pub fn resize_context_pair<P: StackPane>(
        &mut self,
        tab_id: u64,
        request: ResizeContextPair,
        actor: impl Debug,
        time_panes: &[P],
    ) -> Result<ContextPairResult, ContextResizeError> {
        let (column, heights) = self
            .context_column(time_panes)
            .ok_or(ContextResizeError::NotDrawn)?;
        let dividers = split::split_column(column.y, column.h, heights)
            .dividers()
            .to_vec();
        let index = self.context_stack.pair_index(&request)?;
        let wanted = request.wanted_y;
        let result =
            self.on_stack(|stack| stack.resize(index, wanted, column, &dividers, STRIP_HEIGHT))?;
        if result.changed {
            tracing::info!(target: "quantick::app", event_code = "LAYOUT_CONTEXT_PAIR_RESIZED",
                tab_id = tab_id, upper_pane_id = request.upper_pane_id,
                lower_pane_id = request.lower_pane_id, ?actor,
                fraction = result.fraction, "a context boundary was resized");
        }
        Ok(result)
    }
}
