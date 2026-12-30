//! The canvas split: which pane is which, and how the window is shared
//! between the flow chart and the context stack.
//!
//! `PaneSide` is the address every reader of the split uses; the divider's
//! handle and the pane fraction are what it drags against. The bands a pane
//! is cut into are [`quantick_chart::pane_bands`]'s.

use eframe::egui;

pub use quantick_chart_interaction::pane::PaneSide;
pub use quantick_workspace::canvas_layout::clamp_pane_fraction;

/// How far the divider's grab area reaches into each pane beside it: 14 px in
/// all around the 1 px line.
pub const CANVAS_DIVIDER_HANDLE_PX: f32 = 6.5;

/// Where [`split_handle`] keeps the ids [`split_takes_press`] asks after.
const SPLIT_HANDLES: &str = "canvas_split_handles";

/// A split's drag over `at`, known to the panes that read the raw pointer.
pub(crate) fn split_handle(ui: &egui::Ui, at: egui::Rect, id: egui::Id) -> egui::Response {
    let key = egui::Id::unique(SPLIT_HANDLES);
    ui.data_mut(|data| data.get_temp_mut_or_default::<egui::IdSet>(key).insert(id));
    ui.interact(at, id, egui::Sense::drag())
}

/// Whether a split takes a press where the pointer is now: egui's own hit test,
/// which the resize cursor follows too.
pub(super) fn split_takes_press(ctx: &egui::Context) -> bool {
    find_split(ctx, |r| r.hovered() || r.dragged()).is_some()
}

/// The split whose grab reaches into `at`.
pub(super) fn split_reaching(ctx: &egui::Context, at: egui::Rect) -> Option<egui::Id> {
    find_split(ctx, |r| r.rect.intersects(at))
}

fn find_split(ctx: &egui::Context, found: impl Fn(egui::Response) -> bool) -> Option<egui::Id> {
    let key = egui::Id::unique(SPLIT_HANDLES);
    let ids = ctx.data(|data| data.get_temp::<egui::IdSet>(key));
    let split = |id: &egui::Id| ctx.read_response(*id).is_some_and(&found);
    ids?.into_iter().find(split)
}
