//! The pointer on the chart, at the window's edge.
//!
//! What a press lands on and what it asks for is decided by the desk
//! (`quantick_paper::desk`); this module is the shell around it. It reads
//! the window's input into the desk's plain values, carries out the command
//! the desk answers with through the account's own funnel, and turns the
//! desk's cursor and geometry back into the window's types.

use eframe::egui;
use quantick_paper::desk::{ChartCommand, ChartFrame, CursorHint, HeldKeys, PriceAxis};

use super::paint_ctx::{bounds, point, pos};
use super::{ChartInput, PaperTrading};
use crate::chart::PriceScale;

/// The chart's scale, as the desk's price axis: the one price-to-pixel law,
/// lent rather than copied.
pub(super) struct Axis<'a>(pub(super) &'a PriceScale);

impl PriceAxis for Axis<'_> {
    fn y(&self, price: f64) -> f32 {
        self.0.y(price)
    }

    fn price_at(&self, y: f32) -> f64 {
        self.0.price_at(y)
    }

    fn is_inverted(&self) -> bool {
        self.0.is_inverted()
    }
}

impl ChartInput<'_> {
    /// The frame, in the desk's plain values.
    fn frame(&self) -> ChartFrame {
        ChartFrame {
            pane: self.pane,
            tape: self.tape,
            chart: bounds(self.chart),
            aim_area: bounds(self.aim_area),
            pointer: self.pointer.map(point),
            primary_pressed: self.primary_pressed,
            primary_down: self.primary_down,
            primary_released: self.primary_released,
            click: self.click,
            keys: HeldKeys {
                shift: self.modifiers.shift,
                command: self.modifiers.command,
                alt: self.modifiers.alt,
            },
            canvas_claimed: self.canvas_claimed,
            on_chrome: self.on_chrome,
            scroll_y: self.scroll_y,
            middle_pressed: self.middle_pressed,
            layer_visible: self.layer_visible,
        }
    }
}

impl PaperTrading {
    /// Where `QUANTICK_PAPER_ORDER_HOVER` parks the hand a capture run does
    /// not have; see `Gesture::forced_hover_pointer`.
    #[must_use]
    pub fn forced_hover_pointer(
        &self,
        chart: egui::Rect,
        tag_right: f32,
        scale: &PriceScale,
    ) -> Option<egui::Pos2> {
        self.paper
            .desk
            .gesture
            .forced_hover_pointer(self.paper.account(), bounds(chart), tag_right, &Axis(scale))
            .map(pos)
    }

    /// Cancel the transient chart interaction — an armed placement or a
    /// grabbed line (dropped without submitting). Called from the app's
    /// escape stack; returns true when there was something to cancel, so
    /// the stack spends exactly one layer on it.
    pub fn cancel_interaction(&mut self) -> bool {
        if self.paper.desk.cancel_gesture() {
            return true;
        }
        if self.paper.account_mut().report.clear_selected_trade() {
            return true;
        }
        // The ruler is the *last* layer, not the first: putting it in front
        // shadowed the two things Escape was already for. A trader with an
        // order armed presses Escape to disarm it, and must not lose the
        // distance rolled for the trade in hand instead.
        self.clear_ruler()
    }

    /// Route pointer input to the simulated lines. Returns true when paper
    /// trading owns the gesture this frame — the chart must not pan and the
    /// drawings must not select under it.
    pub fn handle_chart_input(&mut self, input: &ChartInput<'_>) -> bool {
        let axis = input.scale.map(Axis);
        let (desk, account) = self.paper.desk_and_account();
        let outcome = desk.handle_input(
            account,
            &input.frame(),
            axis.as_ref().map(|axis| axis as &dyn PriceAxis),
        );
        if let Some(command) = outcome.command {
            self.apply(command);
        }
        outcome.owned
    }

    /// Carry out what a press asked for — the tab paper's `carry_out`,
    /// through the account's own funnel. The host shows the ticket's
    /// complaint, and re-reads the report if a close reached the journal.
    fn apply(&mut self, command: ChartCommand) {
        if let Err(message) = self.paper.carry_out(command) {
            self.show_toast(message.to_string());
        }
        self.paper.account_mut().follow_journal();
    }

    /// The cursor that announces what is under the pointer; `None` away
    /// from everything, so the caller falls through to the drawings' own
    /// cursors. `chart` is the tag band (`order_tag_band`). See
    /// `Gesture::hover_cursor`.
    #[must_use]
    pub fn hover_cursor(
        &self,
        pointer: egui::Pos2,
        chart: egui::Rect,
        scale: &PriceScale,
    ) -> Option<egui::CursorIcon> {
        self.paper
            .desk
            .gesture
            .hover_cursor(
                self.paper.account(),
                point(pointer),
                bounds(chart),
                &Axis(scale),
            )
            .map(|hint| match hint {
                CursorHint::PointingHand => egui::CursorIcon::PointingHand,
                CursorHint::ResizeVertical => egui::CursorIcon::ResizeVertical,
            })
    }
}

#[cfg(test)]
impl PaperTrading {
    /// The overlay control under the pointer; see `Gesture::control_at`.
    pub(crate) fn control_at(
        &self,
        pointer: egui::Pos2,
        chart: egui::Rect,
        scale: &PriceScale,
    ) -> Option<quantick_paper::desk::PaperControl> {
        self.paper.desk.gesture.control_at(
            self.paper.account(),
            point(pointer),
            bounds(chart),
            &Axis(scale),
        )
    }
}
