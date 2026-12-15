//! The canvas layout model: what panes a tab draws, and in what order. The
//! window carves pixels from these shares in `crates/ui-egui`'s `canvas_layout`.
//!
//! This module owns the one piece of the layout that has to be right before
//! anything else can be: **pane identity**. Pane ids namespace every egui
//! interaction a pane registers, so they have to be unique across the whole
//! window rather than within a tab — two panes sharing an id share a drag.
//!
//! It replaces an arithmetic allocator (`tab * 2`, `tab * 2 + 1`) that could
//! only ever hand out two ids per tab. That arithmetic was not merely a limit:
//! a third pane on tab 0 would have taken id 2, which is tab 1's flow pane,
//! and the two would have shared every gesture egui keys by id.

/// Hands out pane ids that are unique for the lifetime of the window.
///
/// Two rules, and the type exists to make both true by construction rather
/// than by review:
///
/// - **Never derived from position.** An id that encoded where a pane sits
///   would move gesture state between panes the moment one was reordered.
/// - **Never reused.** egui keys interaction state by id across frames, so a
///   recycled id inherits the dead pane's drag, scroll and popup state. A
///   monotonic counter is the whole mechanism: ids are spent, not recovered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaneIdAllocator {
    /// The next id to hand out. Only ever increases.
    next: u64,
}

impl Default for PaneIdAllocator {
    fn default() -> Self {
        Self::new()
    }
}

impl PaneIdAllocator {
    /// An allocator that has handed out nothing yet.
    #[must_use]
    pub const fn new() -> Self {
        Self { next: 0 }
    }

    /// The next unused pane id.
    ///
    /// Panics only after 2^64 panes, which is not a state a trading session
    /// reaches; the saturating arithmetic is here so that the failure mode, if
    /// the impossible happened, is a stuck id rather than a wrapped one that
    /// silently collides with pane 0.
    pub fn alloc(&mut self) -> u64 {
        let id = self.next;
        self.next = self.next.saturating_add(1);
        id
    }

    /// How many ids have been spent. Test and diagnostic use only — nothing
    /// may derive a pane's identity from it.
    #[must_use]
    #[cfg(test)]
    pub const fn spent(&self) -> u64 {
        self.next
    }
}

pub use crate::canvas::{
    CANVAS_DIVIDER_PX, COLLAPSE_AT_PX, COLLAPSED_HIT_PX, COLLAPSED_PANE_WIDTH_PX, LAYOUT_PRESETS,
    LayoutPreset, MAX_CANVAS_PANES, MIN_PANE_WIDTH_PX, PaneKind, PresetGroup, preset,
};

/// The layout strip's height under each chart, in pixels: one text line, its
/// padding, and a floating horizontal scrollbar when the pane cannot hold the
/// whole catalogue. A context resize keeps it clear.
pub const STRIP_HEIGHT: f32 = 28.0;

pub mod column;
#[cfg(test)]
mod column_tests;
#[cfg(test)]
mod landing_tests;
pub mod named;
pub mod split;
pub mod stack;
#[cfg(test)]
mod stack_tests;

pub use column::{ColumnFrame, column_frame};
pub use named::{CanvasLayout, lay_recipe_canvas, recipe_canvas};
pub use split::{Span, Split, split};
pub use stack::{
    ContextPairResult, ContextResizeError, ContextStack, ResizeContextPair, StackFrame, on_stack,
    stack_collapsed,
};

/// Most context panes one tab may stack beside the flow pane.
///
/// One fewer than [`MAX_CANVAS_PANES`], because the flow pane is always one of
/// them: quantick's canvas is the heatmap plus whatever context stands beside
/// it, never context alone plus more context.
pub const MAX_CONTEXT_PANES: usize = MAX_CANVAS_PANES - 1;

/// Where the divider sits when the split is first shown.
///
/// Roughly a third to the context pane, the rest to the flow pane. An even
/// split says the two charts matter equally, and in quantick they do not: the
/// heatmap is what the product is for, and the timeframe chart beside it is
/// context. The opening canvas should say so before the trader touches
/// anything — a default is an argument about what matters.
pub const DEFAULT_PANE_FRACTION: f32 = 0.35;

/// Hold a stored split inside the canvas.
///
/// A sanity clamp, not a floor. The floor is
/// [`MIN_PANE_WIDTH_PX`], and it is applied where the canvas
/// width is known — inside the splitter, on every frame, for every pane.
/// Holding a *second* floor here as a share of the canvas is what made
/// collapse-by-drag unreachable: the share (a quarter) always bound before the
/// width (120 px) could, so a drag restarted at 400 px of a 1600 px canvas
/// every frame and could never travel far enough in one to dismiss the column.
/// One floor, one owner, and it is the one that knows how wide the canvas is.
#[must_use]
pub fn clamp_pane_fraction(fraction: f32) -> f32 {
    if fraction.is_finite() {
        fraction.clamp(0.0, 1.0)
    } else {
        DEFAULT_PANE_FRACTION
    }
}

/// What decides one pane's width.
///
/// Deliberately the same shape as `indicators::PaneSizing`, which solves this
/// problem on the vertical axis. Two different vocabularies for "how big is
/// this pane" is how the two axes would start disagreeing about what a drag
/// means.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PaneWidth {
    /// The layout decides: share what the explicit panes left over, evenly.
    Auto,
    /// The trader dragged a divider to this share of the canvas.
    Manual(f32),
    /// Collapsed by hand. Takes [`COLLAPSED_PANE_WIDTH_PX`] however much room
    /// there is, and springs back to `restore` when it is expanded — so a
    /// pane returns to the width it had rather than to a default that would
    /// silently discard the trader's own sizing.
    Collapsed { restore: f32 },
}

impl PaneWidth {
    /// Whether this pane is collapsed to its rail.
    #[must_use]
    pub const fn is_collapsed(self) -> bool {
        matches!(self, Self::Collapsed { .. })
    }
}

/// What the dividers around the pane at `index` will take out of its share.
///
/// A pane's share buys the span between two divider *centres*, and each
/// divider is painted half inside each neighbour. An interior pane therefore
/// pays a full divider, an edge pane half of one. A collapsed pane has to buy
/// that back, or its rail would come out narrower than the grip it carries.
fn divider_cost_px(index: usize, count: usize) -> f32 {
    let half = CANVAS_DIVIDER_PX / 2.0;
    let before = if index > 0 { half } else { 0.0 };
    let after = if index + 1 < count { half } else { 0.0 };
    before + after
}

/// Resolve `widths` into the share of `total_px` each pane asks for.
///
/// `shares` holds one slot per entry of `widths`, so a per-frame caller decides
/// where they live. Shares sum to one. Collapsed panes are converted to the share their rail
/// costs, `Auto` panes divide what is left evenly, and `Manual` panes keep
/// what they were dragged to.
pub fn resolve_shares(widths: &[PaneWidth], total_px: f32, shares: &mut [f32]) {
    let count = widths.len();
    let collapsed_share = |index: usize| {
        if total_px > 0.0 {
            (COLLAPSED_PANE_WIDTH_PX + divider_cost_px(index, count)) / total_px
        } else {
            0.0
        }
    };

    // Pass one: the panes that named a size get served first, exactly as
    // `indicators::split_panes` serves explicit heights before automatic ones.
    let mut claimed = 0.0_f32;
    let mut auto_count = 0_usize;
    for (index, width) in widths.iter().enumerate() {
        match *width {
            PaneWidth::Collapsed { .. } => claimed += collapsed_share(index),
            PaneWidth::Manual(share) => claimed += share.clamp(0.0, 1.0),
            PaneWidth::Auto => auto_count += 1,
        }
    }

    // Pass two: whatever is left is divided evenly among the rest.
    let auto_share = if auto_count == 0 {
        0.0
    } else {
        ((1.0 - claimed) / auto_count as f32).max(0.0)
    };
    for (index, width) in widths.iter().enumerate() {
        shares[index] = match *width {
            PaneWidth::Collapsed { .. } => collapsed_share(index),
            PaneWidth::Manual(share) => share.clamp(0.0, 1.0),
            PaneWidth::Auto => auto_share,
        };
    }

    // The shares must spend the row exactly once. Renormalising rather than
    // trusting the arithmetic is what keeps a saved fraction from a different
    // window size — or a preset whose manual shares do not add up — from
    // leaving a strip of the canvas unpainted.
    let sum: f32 = shares.iter().sum();
    if sum > f32::EPSILON {
        for share in shares.iter_mut() {
            *share /= sum;
        }
    } else if !shares.is_empty() {
        let even = 1.0 / shares.len() as f32;
        shares.iter_mut().for_each(|share| *share = even);
    }

    apply_min_width(shares, widths, total_px);
}

/// Raise any open pane that fell below [`MIN_PANE_WIDTH_PX`] back to it,
/// taking the difference from the panes that have room to give.
///
/// Skipped entirely when the row cannot afford every pane its floor: a window
/// dragged narrower than its panes need is a real state, and the honest answer
/// is thin panes rather than a layout that overflows the canvas it was given.
/// Collapsed panes are never raised — a rail is a deliberate width, not a pane
/// that lost an argument with the arithmetic.
fn apply_min_width(shares: &mut [f32], widths: &[PaneWidth], total_px: f32) {
    if total_px <= 0.0 || shares.len() < 2 {
        return;
    }
    let floor = MIN_PANE_WIDTH_PX / total_px;
    let open = |index: usize| !widths[index].is_collapsed();

    let mut committed = 0.0_f32;
    let mut open_count = 0_usize;
    for (index, share) in shares.iter().enumerate() {
        if open(index) {
            open_count += 1;
        } else {
            committed += *share;
        }
    }
    if open_count == 0 || committed + floor * open_count as f32 > 1.0 {
        return;
    }

    // One pass, not a loop: everyone under the floor is raised to it, and
    // everyone above pays in proportion to how far above they are. The sum is
    // preserved by construction, so the row still spends the canvas once.
    let mut deficit = 0.0_f32;
    let mut surplus = 0.0_f32;
    for (index, share) in shares.iter().enumerate() {
        if !open(index) {
            continue;
        }
        if *share < floor {
            deficit += floor - *share;
        } else {
            surplus += *share - floor;
        }
    }
    if deficit <= f32::EPSILON || surplus <= f32::EPSILON {
        return;
    }
    let levy = (deficit / surplus).min(1.0);
    for (index, share) in shares.iter_mut().enumerate() {
        if !open(index) {
            continue;
        }
        if *share < floor {
            *share = floor;
        } else {
            *share -= (*share - floor) * levy;
        }
    }
}

#[cfg(test)]
#[path = "canvas_layout_inline_tests.rs"]
mod canvas_layout_inline_tests;

#[cfg(test)]
#[path = "kind_tests.rs"]
mod kind_tests;

#[cfg(test)]
#[path = "recipe_tests.rs"]
mod recipe_tests;
