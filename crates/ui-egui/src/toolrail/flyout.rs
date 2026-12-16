//! The family slot and the flyout it opens: one row per member, with the
//! star that pins a member to the favourites section.

use super::{
    FLYOUT_CORNER_RADIUS_PX, FLYOUT_HEADER_TEXT_PX, FLYOUT_STAR_HIT_PX, Intent, RailPaint,
    RailSlot, TOOLBOX_CARET_ZONE_PX, TOOLBOX_FLYOUT_ROW_HEIGHT_PX, TOOLBOX_FLYOUT_WIDTH_PX,
    TOOLBOX_ITEM_GAP_PX, TOOLBOX_MARGIN_PX, Tool, ToolboxDock, tool_slots,
};
use quantick_drawings::{DrawingTool, ToolFamily};
use crate::scene_painter::{self, boxed};
use crate::theme;
use crate::widgets::{IconButton, TOOLRAIL_ICON};
use eframe::egui;
use quantick_ui_model::tool_rail::scene::{self, FLYOUT_STAR_RIGHT_INSET_PX};

impl RailPaint<'_, '_> {
    /// The family split button: left-click arms the shown member; the caret
    /// zone or a right-click opens the member flyout.
    pub(super) fn draw_family_slot(
        &mut self,
        ui: &mut egui::Ui,
        family: ToolFamily,
        members: &[DrawingTool],
    ) {
        let palette = theme::get(ui.ctx());
        let shown = self.family_member(family, members);
        let armed = self
            .tool
            .drawing_tool()
            .is_some_and(|tool| members.contains(&tool));
        let icon = shown.map_or(family.icon, DrawingTool::icon);
        let strokes = shown.map_or(family.icon_strokes, DrawingTool::icon_strokes);
        let dots = shown.map_or(family.icon_dots, DrawingTool::icon_dots);
        let letter = shown.map_or(family.icon_letter, DrawingTool::icon_letter);
        let hover = shown.map_or(family.title, DrawingTool::hover_text);
        let response = IconButton::new(icon, TOOLRAIL_ICON)
            .vector_icon(strokes, dots, letter)
            .active(armed)
            .active_marker(super::marker_edge(self.dock))
            .hover_text(hover)
            .show(ui);
        let badge_shown = shown
            .map(Tool::Drawing)
            .is_some_and(|tool| self.paint_draft_badge(ui, &response, tool));

        // The caret marks the flyout; it yields the corner to a draft badge,
        // because a tool mid-draft is unambiguously armed already.
        let caret_zone = egui::Rect::from_min_max(
            egui::pos2(
                response.rect.right() - TOOLBOX_CARET_ZONE_PX,
                response.rect.bottom() - TOOLBOX_CARET_ZONE_PX,
            ),
            response.rect.max,
        );
        if !badge_shown && ui.is_rect_visible(response.rect) {
            let prim = scene::family_caret(boxed(response.rect), armed, response.hovered());
            scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &[prim], &palette);
        }

        #[cfg(test)]
        if let Some(slot) = self
            .view
            .button_rects
            .iter_mut()
            .find(|slot| slot.is_none())
        {
            let recorded = shown.unwrap_or(members[0]);
            *slot = Some((Tool::Drawing(recorded), response.rect));
        }

        #[cfg(any(feature = "drawing-harness", test))]
        if self.requested_flyout.as_deref() == Some(family.id) {
            self.view.flyout_anchor = Some(response.rect);
            self.update(Intent::OpenFlyout(family.id));
        }

        let caret_clicked = response.clicked()
            && response
                .interact_pointer_pos()
                .is_some_and(|position| caret_zone.contains(position));
        if response.secondary_clicked() || caret_clicked {
            self.view.flyout_anchor = Some(response.rect);
            self.update(Intent::OpenFlyout(family.id));
        } else if response.clicked() {
            self.update(Intent::Pick(Tool::Drawing(shown.unwrap_or(members[0]))));
        }
    }

    /// The open family flyout, on the rail's chart-facing side, first row
    /// aligned with the slot's leading edge.
    pub(super) fn draw_family_flyout(&mut self, ctx: &egui::Context) {
        let palette = theme::get(ctx);
        let Some((family_id, anchor)) = self.flyout.zip(self.view.flyout_anchor) else {
            return;
        };
        let Some((family, members)) = tool_slots().iter().find_map(|slot| match slot {
            RailSlot::Family { family, members } if family.id == family_id => {
                Some((*family, members.as_slice()))
            }
            _ => None,
        }) else {
            self.update(Intent::CloseFlyout);
            return;
        };

        if ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
            self.update(Intent::CloseFlyout);
            return;
        }

        let screen = ctx.content_rect();
        let height =
            TOOLBOX_FLYOUT_ROW_HEIGHT_PX * (members.len() + 1) as f32 + 2.0 * TOOLBOX_ITEM_GAP_PX;
        let position = match self.dock {
            ToolboxDock::Left => egui::pos2(anchor.right() + TOOLBOX_MARGIN_PX, anchor.top()),
            ToolboxDock::Top => egui::pos2(anchor.left(), anchor.bottom() + TOOLBOX_MARGIN_PX),
            ToolboxDock::Bottom => {
                egui::pos2(anchor.left(), anchor.top() - TOOLBOX_MARGIN_PX - height)
            }
        };
        let max_position = egui::pos2(
            (screen.right() - TOOLBOX_FLYOUT_WIDTH_PX).max(screen.left()),
            (screen.bottom() - height).max(screen.top()),
        );
        let position = position.clamp(screen.min, max_position);

        let area = egui::Area::new(egui::Id::unique("toolbox_family_flyout"))
            .order(egui::Order::Foreground)
            .fixed_pos(position)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style())
                    .fill(palette.control())
                    .stroke(egui::Stroke::new(1.0_f32, palette.border()))
                    .corner_radius(egui::CornerRadius::same(FLYOUT_CORNER_RADIUS_PX as u8))
                    .show(ui, |ui| {
                        ui.set_width(TOOLBOX_FLYOUT_WIDTH_PX - 2.0 * TOOLBOX_ITEM_GAP_PX);
                        ui.label(
                            egui::RichText::new(family.title)
                                .color(palette.text_muted())
                                .font(crate::theme::get(ui.ctx()).font_at(
                                    quantick_appearance::FontRole::Heading,
                                    FLYOUT_HEADER_TEXT_PX,
                                )),
                        );
                        for member in members {
                            match self.draw_flyout_row(ui, *member) {
                                Some(FlyoutClick::Arm) => {
                                    self.update(Intent::Pick(Tool::Drawing(*member)));
                                    self.update(Intent::CloseFlyout);
                                }
                                // Starring neither arms nor closes: the
                                // trader is curating the rail, not drawing.
                                Some(FlyoutClick::ToggleFavorite) => {
                                    self.toggle_favorite(*member);
                                }
                                None => {}
                            }
                        }
                    });
            });

        // A press anywhere outside closes the flyout without arming.
        if self.flyout.is_some() {
            let pressed_outside = ctx.input(|input| {
                input.pointer.any_pressed()
                    && input.pointer.interact_pos().is_some_and(|position| {
                        !area.response.rect.contains(position) && !anchor.contains(position)
                    })
            });
            if pressed_outside {
                self.update(Intent::CloseFlyout);
            }
        }
    }

    /// One flyout row: glyph with its favorite star, name, right-aligned
    /// shortcut. Returns what the click asked for, `None` when nothing was
    /// clicked.
    fn draw_flyout_row(&mut self, ui: &mut egui::Ui, member: DrawingTool) -> Option<FlyoutClick> {
        let palette = theme::get(ui.ctx());
        let width = ui.available_width();
        let (rect, response) = ui.allocate_exact_size(
            egui::vec2(width, TOOLBOX_FLYOUT_ROW_HEIGHT_PX),
            egui::Sense::click(),
        );
        // The star holds the row's right edge. Its hit zone outranks the
        // row: a click there curates favorites, everywhere else arms.
        let star_center = egui::pos2(rect.right() - FLYOUT_STAR_RIGHT_INSET_PX, rect.center().y);
        let star_zone =
            egui::Rect::from_center_size(star_center, egui::Vec2::splat(FLYOUT_STAR_HIT_PX));
        let favorite = self.is_favorite(member);
        #[cfg(test)]
        self.view.flyout_rects.push((member, rect));
        #[cfg(test)]
        self.view.flyout_star_rects.push((member, star_zone));
        if ui.is_rect_visible(rect) {
            let armed = self.tool == Tool::Drawing(member);
            let prims = scene::flyout_row(
                boxed(rect),
                member,
                armed,
                response.hovered(),
                favorite,
                &palette.resolved,
            );
            scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &prims, &palette);
        }
        if response.clicked() {
            let on_star = response
                .interact_pointer_pos()
                .is_some_and(|position| star_zone.contains(position));
            if on_star {
                return Some(FlyoutClick::ToggleFavorite);
            }
            return Some(FlyoutClick::Arm);
        }
        None
    }
}

/// What a click on a flyout row asked for.
enum FlyoutClick {
    /// Arm the row's tool and close the flyout.
    Arm,
    /// Star or unstar the row's tool; the flyout stays open.
    ToggleFavorite,
}
