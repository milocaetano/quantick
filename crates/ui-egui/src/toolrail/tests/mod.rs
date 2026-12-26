use crate::event_test_support::pointer_button;
use crate::panel_test_support::TestPass as _;
// The `toolrail/mod.rs` unit tests, moved out of the file so a session opening
// the rail no longer reads 1,323 lines of tests it did not ask for. The
// rail's own `#[cfg(test)]` instrumentation -- its recorders, probe fields
// and initialisers -- stays in the host, where the production code that
// carries it lives.
//
// They stay a child module of `crate::toolrail` rather than moving to an
// integration test: a child sees its ancestor's private items, so the move
// widens no visibility in production code, and the `use super::*` below is
// the line the module already had inline.

use crate::panel_test_support::ShowInRoot as _;
use super::*;
use quantick_drawings::DRAWING_TOOLS;
use quantick_ui_model::tool_rail::{Effect, Facts};
use crate::drawings::Drawings;

mod launch;
mod rail_dock_and_layout;
mod rail_favorites_and_arming;
mod rail_scroll_and_reach;

pub(crate) trait ToolRailTestExt {
    fn draw(&mut self, ctx: &egui::Context, drawings: &mut Drawings, manager_open: &mut bool) {
        self.draw_asking(ctx, drawings, manager_open, &mut Vec::new());
    }
    /// Draws, pushing onto `asked` what only the app's window can settle.
    fn draw_asking(
        &mut self,
        ctx: &egui::Context,
        drawings: &mut Drawings,
        manager_open: &mut bool,
        asked: &mut Vec<Effect>,
    );
    /// The star of `tool`'s row in the open flyout, as the last frame drew it.
    fn flyout_star_rect(&self, tool: DrawingTool) -> Option<egui::Rect>;
    fn launch_pending_for_test(&self) -> (Option<f32>, Option<&str>);
    fn launch_draw_for_test(&mut self, ctx: &egui::Context, size: egui::Vec2);
    fn launch_rendered_for_test(&self) -> (bool, f32, Option<&str>);
}
impl ToolRailTestExt for ToolRail {
    fn draw_asking(
        &mut self,
        ctx: &egui::Context,
        drawings: &mut Drawings,
        manager_open: &mut bool,
        asked: &mut Vec<Effect>,
    ) {
        self.update(Intent::Observe(Facts {
            count: drawings.items().len(),
            draft: drawings.draft().is_some(),
            draft_len: drawings.draft_len(),
            all_hidden: drawings.all_hidden(),
            all_locked: drawings.all_locked(),
            manager_open: *manager_open,
        }));
        self.with_updates(
            |response| {
                for effect in response.model_effects {
                    if let quantick_ui_model::HostEffect::ToolRail(effects) = effect {
                        for effect in effects {
                            match effect {
                                Effect::SetAllHidden(hidden) => drawings.set_all_hidden(hidden),
                                Effect::SetAllLocked(locked) => drawings.set_all_locked(locked),
                                Effect::SetManagerOpen(open) => *manager_open = open,
                                other => asked.push(other),
                            }
                        }
                    }
                }
            },
            |view, session| {
                crate::panel_test_support::in_root(ctx, |target| {
                    crate::surfaces::View::paint_updated(view, session, target, None)
                })
            },
        );
    }

    fn flyout_star_rect(&self, tool: DrawingTool) -> Option<egui::Rect> {
        let mut stars = self.view.flyout_star_rects.iter();
        stars.find_map(|(drawn, rect)| (*drawn == tool).then_some(*rect))
    }

    /// Read the launch request before the real draw is allowed to consume it.
    fn launch_pending_for_test(&self) -> (Option<f32>, Option<&str>) {
        (
            self.model_state.requested_scroll,
            self.model_state.requested_flyout.as_deref(),
        )
    }

    fn launch_draw_for_test(&mut self, ctx: &egui::Context, size: egui::Vec2) {
        rail_frame_with(
            self,
            &mut Drawings::default(),
            ctx,
            egui::Rect::from_min_size(egui::Pos2::ZERO, size),
            Vec::new(),
        );
    }

    fn launch_rendered_for_test(&self) -> (bool, f32, Option<&str>) {
        (
            self.view.band_rect.is_some(),
            self.view.band_offset,
            self.model_state.flyout,
        )
    }
}

fn draw_rail_frame(
    rail: &mut ToolRail,
    ctx: &egui::Context,
    screen: egui::Rect,
    events: Vec<egui::Event>,
) {
    let mut drawings = Drawings::default();
    rail_frame_with(rail, &mut drawings, ctx, screen, events);
}

fn rail_frame_with(
    rail: &mut ToolRail,
    drawings: &mut Drawings,
    ctx: &egui::Context,
    screen: egui::Rect,
    events: Vec<egui::Event>,
) -> Vec<Effect> {
    let input = egui::RawInput {
        screen_rect: Some(screen),
        events,
        ..Default::default()
    };
    let (mut manager_open, mut asked) = (false, Vec::new());
    let _ = ctx.test_pass(input, |ctx| {
        rail.draw_asking(ctx, drawings, &mut manager_open, &mut asked)
    });
    asked
}

fn click_at(
    rail: &mut ToolRail,
    drawings: &mut Drawings,
    ctx: &egui::Context,
    screen: egui::Rect,
    position: egui::Pos2,
) -> Vec<Effect> {
    let mut asked = rail_frame_with(
        rail,
        drawings,
        ctx,
        screen,
        vec![
            egui::Event::PointerMoved(position),
            pointer_button(position, true),
        ],
    );
    asked.extend(rail_frame_with(
        rail,
        drawings,
        ctx,
        screen,
        vec![
            egui::Event::PointerMoved(position),
            pointer_button(position, false),
        ],
    ));
    asked
}

/// The first family slot and its members — every favorites test walks
/// in through a real family flyout, the way the trader does.
fn first_family() -> &'static [DrawingTool] {
    tool_slots()
        .iter()
        .find_map(|slot| match slot {
            RailSlot::Family { members, .. } => Some(members.as_slice()),
            RailSlot::Single(_) => None,
        })
        .expect("the registry folds at least one family")
}

/// Open the family's flyout through the slot's caret zone and give the
/// next frame a chance to record the row and star rects.
fn open_flyout(
    rail: &mut ToolRail,
    drawings: &mut Drawings,
    ctx: &egui::Context,
    screen: egui::Rect,
    members: &[DrawingTool],
) {
    rail_frame_with(rail, drawings, ctx, screen, Vec::new());
    let slot = rail
        .button_rect(Tool::Drawing(members[0]))
        .expect("the family slot rendered");
    click_at(rail, drawings, ctx, screen, slot.max - egui::vec2(3.0, 3.0));
    rail_frame_with(rail, drawings, ctx, screen, Vec::new());
    assert!(
        rail.model_state.flyout.is_some(),
        "the caret click opened the flyout"
    );
}

/// Lay out a central panel with the rail in a given state and report the
/// rect the chart is left with. `visible: false` gives the baseline: what
/// the canvas looks like when no rail is competing for it.
fn central_rect_with_rail(screen: egui::Rect, dock: ToolboxDock, visible: bool) -> egui::Rect {
    let ctx = egui::Context::default();
    let mut rail = ToolRail::new_rail();
    rail.set_visible(visible);
    rail.set_dock(dock);
    let mut central = egui::Rect::NOTHING;
    let input = egui::RawInput {
        screen_rect: Some(screen),
        ..Default::default()
    };
    let mut drawings = Drawings::default();
    let mut manager_open = false;
    let _ = ctx.test_pass(input, |ctx| {
        rail.draw(ctx, &mut drawings, &mut manager_open);
        egui::CentralPanel::default().show_in_root(ctx, |ui| {
            central = ui.max_rect();
        });
    });
    central
}

/// A screen short enough to push the rail into the band, tall enough to
/// stay clear of Compact.
fn scrolling_screen() -> egui::Rect {
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 560.0));
    let slots = tool_slots().len();
    assert_eq!(
        stage_for(560.0, slots, 0),
        RailStage::Scroll,
        "the fixture height must exercise the band"
    );
    screen
}

/// Click a chevron and let the rail settle. The trailing one is drawn
/// past the band, so it lands on the frame the rail requests next.
fn click_chevron(
    rail: &mut ToolRail,
    drawings: &mut Drawings,
    ctx: &egui::Context,
    screen: egui::Rect,
    arrow: egui::Rect,
) {
    click_at(rail, drawings, ctx, screen, arrow.center());
    rail_frame_with(rail, drawings, ctx, screen, Vec::new());
}

/// Ids of the first `count` registry tools, for starring in bulk.
fn tool_ids(count: usize) -> Vec<String> {
    DRAWING_TOOLS
        .iter()
        .take(count)
        .map(|tool| tool.id().to_owned())
        .collect()
}

/// Every tool the band actually showed this frame — allocated *and*
/// inside the viewport, which is what "reachable" means once it clips.
fn tools_on_screen(rail: &ToolRail) -> Vec<DrawingTool> {
    let Some(band) = rail.view.band_rect else {
        return Vec::new();
    };
    rail.view
        .button_rects
        .iter()
        .flatten()
        .filter(|(_, rect)| band.contains_rect(*rect))
        .filter_map(|(tool, _)| tool.drawing_tool())
        .collect()
}
