//! The layout strip's model: the footer each drawn pane reserved, the tabs it
//! draws in catalogue order, and what a click on one asks for.
//!
//! Contract: read from the layout book and the open rename alone; the window
//! paints a [`StripModel`] and answers with a [`StripAction`], never editing
//! the book. Owner: `quantick_ui_model`.

use quantick_chart::geometry::PixelRect;
use quantick_workspace::layout_document::{ChartLayout, LayoutBook, LayoutId, MAX_LAYOUTS};

use crate::HostEffect;
use crate::layout_dialogs::{Effects, State, StripAction};
use crate::layout_ops::PaneAt;

/// Gap between tabs.
pub const TAB_GAP_PX: f32 = 2.0;
/// Width of the rename box: room for
/// [`MAX_LAYOUT_NAME`](quantick_workspace::layout_document::MAX_LAYOUT_NAME)
/// characters of body text, so the longest legal name is typed without
/// scrolling.
pub const RENAME_WIDTH_PX: f32 = 150.0;
/// Size of the `+` glyph, a touch larger than the labels so it reads as a
/// button rather than a tab called "+".
pub const ADD_ICON_SIZE_PX: f32 = 12.0;
/// Thin floating scrollbar fits below the footer labels without shrinking them.
pub const SCROLLBAR_WIDTH_PX: f32 = 3.0;

/// One visible pane's strip: whose it is, where, and the layout it lights.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PaneStrip {
    pub at: PaneAt,
    /// The pane's stable id.
    pub pane: u64,
    pub rect: PixelRect,
    pub active: LayoutId,
}

/// What the app hands the strip each frame.
pub struct StripModel<'a> {
    layouts: &'a [ChartLayout],
    /// The layout this strip's own pane shows — the one it lights.
    pub active: LayoutId,
    /// The layout under rename and its draft when this pane owns the editor.
    /// Other pane strips keep drawing the shared catalogue normally.
    rename: Option<(LayoutId, String)>,
    /// Whether another layout may be added.
    pub can_add: bool,
    /// Whether a layout may be deleted (never the last).
    pub can_delete: bool,
}

/// One tab of the strip, in catalogue order.
pub struct StripTab<'a> {
    pub layout: &'a ChartLayout,
    pub active: bool,
    /// The name being typed in place of the tab.
    pub draft: Option<&'a str>,
}

impl<'a> StripModel<'a> {
    /// The model of `strip` over `book` and the dialogs' open rename.
    #[must_use]
    pub fn of(book: &'a LayoutBook, dialogs: &State, strip: &PaneStrip) -> Self {
        let layouts = book.layouts();
        let own = |rename: &&crate::layout_dialogs::Rename| (rename.tab, rename.pane) == strip.at;
        let rename = dialogs.rename().filter(own);
        Self {
            layouts,
            active: strip.active,
            rename: rename.map(|rename| (rename.layout, rename.draft.clone())),
            can_add: layouts.len() < MAX_LAYOUTS,
            can_delete: layouts.len() > 1,
        }
    }

    pub fn tabs(&self) -> impl Iterator<Item = StripTab<'_>> {
        self.layouts.iter().map(move |layout| {
            let rename = self.rename.as_ref().filter(|(id, _)| *id == layout.id);
            StripTab {
                layout,
                active: layout.id == self.active,
                draft: rename.map(|(_, draft)| draft.as_str()),
            }
        })
    }
}

impl StripTab<'_> {
    /// What a click asks for: a double one renames, a single one switches
    /// unless the tab is already lit.
    #[must_use]
    pub fn click(&self, clicked: bool, double: bool) -> Option<StripAction> {
        let id = self.layout.id;
        if double {
            Some(StripAction::BeginRename(id))
        } else {
            (clicked && !self.active).then_some(StripAction::Switch(id))
        }
    }
}

/// What the layout dialogs asked of the host in `effects`.
pub fn dialog_requests(effects: Vec<HostEffect>) -> impl Iterator<Item = Effects> {
    effects.into_iter().filter_map(|effect| {
        if let HostEffect::LayoutDialogs(effect) = effect
            && effect != Effects::None
        {
            Some(effect)
        } else {
            None
        }
    })
}
