//! The tab's canvas as the window holds it: the headless arrangement
//! (`crate::canvas_model`), the canvas the last frame painted and
//! the context panes a layout switch builds; beside it, what paint and input
//! keep between frames ([`CanvasUi`]).

use crate::canvas_model::CanvasModel;
use crate::pane_core::PaneCore;
use crate::pane_stack::TabPane;
use crate::tab_shell::TabShell;
use std::ops::DerefMut;

use quantick_chart::state::BarConfiguration;
#[cfg(any(feature = "harness", feature = "test-support", test))]
use quantick_chart_interaction::pane::PaneSide;
use quantick_workspace::canvas::CanvasRect;
use quantick_workspace::canvas_layout::CanvasLayout;
use quantick_workspace::canvas_layout::{LayoutPreset, PaneIdAllocator, PaneKind};

/// The geometry owner of one tab's canvas: the headless [`CanvasModel`]
/// and the canvas the last frame painted. The tab holds one and reads its
/// panes against it; the painter writes the canvas back.
pub struct TabCanvas {
    /// The arrangement, folds and drags: `crate::canvas_model`.
    pub model: CanvasModel,
    /// The canvas the last drawn frame used. See `Tab::last_canvas_width`.
    pub last_canvas: CanvasRect,
}

impl Default for TabCanvas {
    fn default() -> Self {
        Self {
            model: CanvasModel::default(),
            last_canvas: CanvasRect::new(0.0, 0.0, 0.0, 0.0),
        }
    }
}

impl std::ops::Deref for TabCanvas {
    type Target = CanvasModel;
    fn deref(&self) -> &CanvasModel {
        &self.model
    }
}

impl std::ops::DerefMut for TabCanvas {
    fn deref_mut(&mut self) -> &mut CanvasModel {
        &mut self.model
    }
}

impl TabCanvas {
    pub fn area(&self) -> quantick_workspace::canvas::CanvasRect {
        self.last_canvas.or_nominal()
    }
    pub fn drawn(&self) -> quantick_workspace::canvas::Drawn {
        quantick_workspace::canvas::Drawn {
            area: self.area(),
            columns: self.column_painted(),
        }
    }
    pub fn with_canvas(
        &self,
        mut recipe: quantick_stores::workspaces::WorkspaceRecipe,
    ) -> quantick_stores::workspaces::WorkspaceRecipe {
        recipe.canvas = self.state.saved_form(
            self.layout.preset(),
            self.split_fraction,
            self.column_painted(),
        );
        recipe
    }
    /// The context pane due in `slot`, empty and opening on what a restored
    /// workspace named for that slot, or `None` when no layout change asked.
    pub(super) fn take_pending_pane<
        P: TabPane + DerefMut<Target = PaneCore<P::Threads, P::Flow>>,
    >(
        &mut self,
        slot: usize,
        ids: &mut PaneIdAllocator,
    ) -> Option<P> {
        // A chart the canvas holds beyond what a layout asked for (one added
        // or floating) is built like any other.
        let time = |(_, kind, _): &(_, PaneKind, _)| *kind == PaneKind::Time;
        let wanted = self.state.panes().iter().filter(|pane| time(pane)).count();
        self.pending_context_panes = (self.pending_context_panes).max(wanted.saturating_sub(slot));
        if self.pending_context_panes == 0 {
            return None;
        }
        self.pending_context_panes -= 1;
        let bars = self.context_opening_bars.get(slot).copied();
        let interval_ms = bars.and_then(BarConfiguration::time_interval_ms);
        let mut pane = P::time(
            ids.alloc(),
            interval_ms.unwrap_or(self.time_pane_opening_interval_ms),
        );
        if let Some(bars) = bars {
            pane.set_spec(bars);
        }
        let saved_style = self.context_opening.take_style(slot + 1);
        pane.presentation.candles =
            quantick_stores::pane_style::restore(saved_style.as_slice(), slot + 1);
        pane.legend_collapsed = self.time_pane_opening_legend_collapsed;
        pane.layout.opening = Some(
            self.context_opening
                .layouts
                .get(slot)
                .copied()
                .flatten()
                .map(quantick_workspace::layout_document::LayoutId),
        );
        Some(pane)
    }

    /// A new chart for `seat`, opening as a chart nobody saved: the canvas's
    /// opening interval, no saved layout.
    pub(super) fn fresh_pane<P: TabPane + DerefMut<Target = PaneCore<P::Threads, P::Flow>>>(
        &self,
        seat: usize,
        ids: &mut PaneIdAllocator,
    ) -> P {
        let mut pane = P::time(ids.alloc(), self.time_pane_opening_interval_ms);
        pane.presentation.candles = quantick_stores::pane_style::restore(&[], seat + 1);
        pane.layout.opening = Some(None);
        pane
    }

    /// Name the layout a context pane will open on when the stack builds it.
    ///
    /// Only for a pane that is not standing yet — a canvas change lands its
    /// panes a frame after the layout that asked for them. A pane already on
    /// the canvas is moved by `QuantickApp::switch_pane_layout`, which
    /// carries its indicators and its drawings across too; writing
    /// `pane.layout` under a standing pane would leave the field disagreeing
    /// with what that chart is showing.
    #[cfg(any(feature = "harness", feature = "test-support", test))]
    pub fn set_opening_layout(
        &mut self,
        side: PaneSide,
        id: quantick_workspace::layout_document::LayoutId,
    ) {
        // The flow pane is built with the tab and is never pending, so the
        // only address that can be waiting is a context slot.
        let PaneSide::Time(slot) = side else {
            debug_assert!(false, "the flow pane is never waiting to be built");
            return;
        };
        if slot >= quantick_workspace::canvas_layout::MAX_CONTEXT_PANES {
            return;
        }
        if self.context_opening.layouts.len() <= slot {
            self.context_opening.layouts.resize(slot + 1, None);
        }
        self.context_opening.layouts[slot] = Some(id.0);
    }
}

/// Lay `tab` out as `preset`, the split where the preset's tree puts it:
/// the one way every picker, menu and call applies a layout. Answers whether
/// the canvas changed.
pub fn pick<S: TabShell>(tab: &mut super::Tab<S>, preset: &'static LayoutPreset) -> bool {
    let read = |canvas: &TabCanvas| (canvas.layout, canvas.state.clone(), canvas.split_fraction);
    let before = read(&tab.canvas);
    tab.set_layout(CanvasLayout::from_preset(preset));
    if tab.canvas.layout.preset() == preset {
        tab.canvas.split_to_preset();
    }
    before != read(&tab.canvas)
}
