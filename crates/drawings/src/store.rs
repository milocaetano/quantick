//! The per-pane collection of drawn objects and its undo history. The
//! behaviour lives in `collection`, `placement` and `clipboard`.

use crate::Drawing;

/// Undo history depth, one entry per committed command (a whole drag or
/// slider gesture is one).
pub const UNDO_HISTORY_LIMIT: usize = 64;

/// One undo step: the whole collection plus the global-hide layer. Selection,
/// viewport and inspector state stay out, so undo never moves the camera.
/// Equality compares the content only, never `seq`.
#[derive(Debug, Clone)]
pub struct UndoEntry<T> {
    pub(crate) items: Vec<Drawing<T>>,
    pub(crate) all_hidden: bool,
    /// When the step joined its stack, on the process-wide
    /// [`next_history_seq`] counter: across panes, the larger is the newer.
    pub(crate) seq: u64,
}

impl<T: PartialEq> PartialEq for UndoEntry<T> {
    fn eq(&self, other: &Self) -> bool {
        self.items == other.items && self.all_hidden == other.all_hidden
    }
}

/// One counter for every pane's undo and redo stacks, so Ctrl+Z can find the
/// newest step across windows. Only its order is read: no clock, and every
/// call answers a larger number than the last.
pub(crate) fn next_history_seq() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// One call placing several objects: the state before it and the history set
/// aside, so it commits as one undo step or retracts to where it began.
#[derive(Debug)]
#[must_use = "a batch is committed or retracted"]
pub struct PlacementBatch<T> {
    pub(crate) baseline: UndoEntry<T>,
    pub(crate) undo: Vec<UndoEntry<T>>,
    pub(crate) redo: Vec<UndoEntry<T>>,
    pub(crate) selected: Option<usize>,
}

#[derive(Debug)]
pub struct Drawings<T> {
    pub(crate) text_spacing: crate::text_scale::TextSpacing,
    pub(crate) note_display: crate::NoteDisplay,
    /// Bumped on every change to the collection; the layout store compares it
    /// to know a pane's drawings need writing.
    pub(crate) revision: u64,
    pub(crate) items: Vec<Drawing<T>>,
    pub(crate) draft: Option<Drawing<T>>,
    pub(crate) selection: quantick_chart_interaction::pane::Selection,
    /// Source of [`DrawingId`](crate::DrawingId)s: never rewound, not by undo
    /// or delete, so an id is never reborn as a different object.
    pub(crate) next_id: u64,
    /// Global hide layer, independent of each drawing's own eye.
    pub(crate) all_hidden: bool,
    pub(crate) undo: Vec<UndoEntry<T>>,
    pub(crate) redo: Vec<UndoEntry<T>>,
    /// Snapshot from a pointer gesture's start, committed as one undo entry.
    pub(crate) gesture_baseline: Option<UndoEntry<T>>,
    /// Alert targets an explicit delete removed, until the host takes them
    /// ([`Self::take_deleted_targets`]).
    pub(crate) deleted_targets: Vec<quantick_workspace::drawing_identity::DurableDrawingRef>,
    /// The strip layout this chart shows, named by its host; `None` shows all.
    pub(crate) layout: Option<quantick_workspace::layout_document::LayoutId>,
    /// The strip layouts the book holds, named by its host: a mark whose
    /// layout is not among them shows on every chart. Empty names no book.
    pub(crate) live_layouts: Vec<quantick_workspace::layout_document::LayoutId>,
    /// New marks made before [`Self::layout`] was named, for the first one.
    pub(crate) unclaimed: Vec<crate::DrawingId>,
    /// The selection the last layout switch let go of; a delete of that layout
    /// takes it back.
    pub(crate) let_go: Option<crate::DrawingId>,
    /// The highest generated name number per prefix handed out or known for
    /// [`Self::name_market`]; never lowered, so no name is reborn.
    pub(crate) name_floors: quantick_workspace::drawing_names::NameFloors,
    /// The market [`Self::name_floors`] were read from.
    pub(crate) name_market: Option<quantick_workspace::market_settings::MarketKey>,
    /// The name a placement call brought, used instead of a generated one.
    pub(crate) pending_name: Option<String>,
    /// The canvas factory-look marks were last dressed for ([`Self::follow_ground`]).
    pub(crate) canvas: quantick_appearance::PaneCanvas,
    /// The palette they were dressed from; `None` before the first call.
    pub(crate) ground_ink: Option<crate::look::GroundInk>,
}

// By hand: a derive would require `T: Default`.
impl<T> Default for Drawings<T> {
    fn default() -> Self {
        Self {
            text_spacing: crate::text_scale::TextSpacing::default(),
            note_display: crate::NoteDisplay::default(),
            revision: 0,
            items: Vec::new(),
            draft: None,
            selection: quantick_chart_interaction::pane::Selection::default(),
            next_id: 0,
            all_hidden: false,
            undo: Vec::new(),
            redo: Vec::new(),
            gesture_baseline: None,
            deleted_targets: Vec::new(),
            layout: None,
            live_layouts: Vec::new(),
            unclaimed: Vec::new(),
            let_go: None,
            name_floors: quantick_workspace::drawing_names::NameFloors::new(),
            name_market: None,
            pending_name: None,
            canvas: quantick_appearance::PaneCanvas::default(),
            ground_ink: None,
        }
    }
}
