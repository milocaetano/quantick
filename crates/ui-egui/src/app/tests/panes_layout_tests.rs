mod pane_model_tests;

use super::tab_workspace_tests::Books as _;
use super::*;
use quantick_control_handlers::layout::LayoutOwner as _;
use quantick_sources::history_reach;

mod pane_chrome_and_shared_marks;
mod pane_gestures_and_axes;
mod pane_layouts_and_restarts;

/// Hold one primary-button gesture across several frames, as a slow hand does.
fn slow_primary_drag(
    h: &mut AppHarness,
    start: egui::Pos2,
    step: egui::Vec2,
    steps: usize,
) -> egui::Pos2 {
    let end = start + step * steps as f32;
    let moves = (1..=steps).map(|n| vec![egui::Event::PointerMoved(start + step * n as f32)]);
    step_with(h, [press_at(start, true)].into_iter().chain(moves));
    step_events(h, vec![pointer_button(end, false)]);
    end
}

/// Click inside `side`'s pane, which focuses it.
fn focus_pane(h: &mut AppHarness, side: PaneSide) {
    let point = pane_point(h.state(), side);
    click_at(h, point);
}

/// How many indicators `side`'s pane shows.
fn indicator_count(app: &QuantickApp, side: PaneSide) -> usize {
    app.active_tab().pane(side).indicators.all().len()
}

/// A second app on the same layouts file, its panes asked to open on the
/// layouts a desk names, before the reload that reads the book.
fn reopen_on(
    path: std::path::PathBuf,
    flow: Option<quantick_workspace::layout_document::LayoutId>,
    context: Option<quantick_workspace::layout_document::LayoutId>,
) -> (AppHarness, mpsc::Receiver<FeedCommand>) {
    let (mut h, commands) = split_harness(200);
    let again = h.state_mut();
    again.runtime.workspace.set_layouts_path(path);
    again
        .active_tab_mut()
        .flow_pane
        .request_opening_layout(flow);
    let context_pane = again.active_tab_mut().pane_mut(PaneSide::Time(0));
    context_pane.request_opening_layout(context);
    (h, commands)
}
