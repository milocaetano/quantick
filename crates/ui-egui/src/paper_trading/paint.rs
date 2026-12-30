//! What paper trading draws on the chart itself.
//!
//! The position line, the resting orders, their bracket legs and the gutter
//! chips that price them - plus [`PaintCtx`], the one place that turns a
//! price into a `y` and a rectangle into a hit test. Every geometry helper a
//! press has to agree with lives here beside the paint that produced it: the
//! ✕ is pressable exactly while it is painted because both ask this module
//! the same question.

use crate::paper_chrome::display_decimal;
use eframe::egui;
use quantick_appearance::paper::{LevelState, outlined_tag};
use quantick_appearance::{PremultipliedRgba, Token};
use quantick_chart::paper_scene::{LINE_WIDTH_PX, POSITION_LINE_WIDTH_PX, PaperFrame, PaperScene};
use quantick_engine::Side;
use quantick_paper::{BracketTarget, ExitPart, OrderRole};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;

use quantick_paper::desk::geometry::TAG_HOVER_SLACK_PX;
use quantick_paper::desk::gesture::leg_level;
use quantick_paper::desk::leg_tag::{AimLeg, LegPaint, aim_leg_text, leg_tag_text};
use quantick_paper::desk::{AimPaint, CmdPreview, PaperDrag, TagKey};
use quantick_paper::format::{aim_label, order_tag_text, rung_tag_text};

use super::paint_ctx::{
    DESK, PaintCtx, bounds, bracket_handle_rect, clamp_tag_center, cmd_preview_layout,
    handles_visible, pos,
};
use super::{Leg, PaperTrading, kind_word, side_word};
use crate::chart::PriceScale;
use crate::{scene_painter, theme};
use quantick_session::paper::Axis;

impl PaperTrading {
    /// Paint the simulated lines and their in-plot tags: pending orders
    /// (dashed, accent), then the position's entry / stop-loss / take-profit
    /// (solid, semantic colors). Gutter chips keep the last-price chip's
    /// geometry and carry *the price and nothing else*, so prices never
    /// disagree about their pixel; the words and the ✕s live in tags
    /// right-anchored inside the plot. Every interactive rect painted here
    /// comes from the same pure geometry the press-time hit-test computes
    /// (`close_button_rect`, `bracket_handle_rect`) — nothing is cached
    /// across frames, because a live chart autoscales between paint and
    /// press. `pointer` is `Some` only on the pane that owns paper input,
    /// so hover affordances paint nowhere else; `aimed_here` says that pane
    /// ran this frame's input even when an overlay hides the pointer.
    /// Returns the rows its price chips took.
    #[expect(
        clippy::too_many_arguments,
        reason = "the pane hands over its frame geometry; bundling it here would rename, not simplify"
    )]
    pub fn draw_layer(
        &self,
        painter: &egui::Painter,
        chart_rect: egui::Rect,
        tag_right: f32,
        axis_x: f32,
        [scale, hand]: [&PriceScale; 2],
        reserved_chip_y: Option<f32>,
        pointer: Option<egui::Pos2>,
        aimed_here: bool,
    ) -> Vec<f32> {
        let palette = theme::get(painter.ctx());
        let measure = scene_painter::FontMeasure(painter.ctx(), &palette);
        let frame = PaperFrame {
            chart: scene_painter::flow_rect(chart_rect),
            tag_right,
            axis_x,
            inside: scale.inside_tags().is_some(),
            reserved_chip_y,
            pointer: pointer.map(Into::into),
        };
        let theme = &palette.resolved;
        let mut ctx = PaintCtx {
            scene: PaperScene::new(theme, &measure, DESK, frame),
            theme,
            chart_rect,
            tag_right,
            axis_x,
            scale,
            hand,
            prices: self.paper.account().prices(),
            pointer,
        };

        let (account, gesture) = (self.paper.account(), &self.paper.desk.gesture);
        for order in account.venue().working_orders() {
            let Some(level) = order.price else { continue };
            let line = PaperDrag::Order(order.id);
            let Some(shown) = gesture.shown_level(line, Some(level), account) else {
                continue;
            };
            let y = ctx.scale.y(shown.price);
            // The order's own line may be scrolled off while a leg of its
            // bracket is still on screen, so the legs are painted before
            // this gate rather than after it. `control_at` offers a leg's
            // cross whenever that leg is visible; skipping the paint here
            // left a cross that cleared a take profit on what looked like
            // empty chart — the inversion of "an invisible control is not a
            // control", and the more dangerous half of it.
            let entry_visible = ctx.in_range(y);
            if !entry_visible {
                self.draw_bracket_of(&mut ctx, BracketTarget::Order(order.id), true, false);
                continue;
            }
            // At rest the tag is a pill; it opens under the pointer. Read,
            // never recomputed — this frame's input already decided it,
            // from the pointer and the rect the *press* will use.
            let open = gesture.open_tag(TagKey::Order(order.id));
            let expanded = open.is_some();
            // The line's own emphasis keeps its own 10 px band: that band
            // is `line_at`'s, so a line that lights up is a line the press
            // can actually grab. The tag opens over a wider row and near a
            // chart edge over a different one, which is why the two
            // questions stayed separate.
            let hovered = ctx.hovers_line(shown.price) || gesture.hovered_order == Some(order.id);
            // A protective leg is a working order like any other, but it
            // is not an entry and must never read as one: it takes its
            // role's colour and says what it does rather than which way it
            // trades. Four accent-dashed `SELL LMT 1` rows over a long the
            // trader is already holding is the misreading this surface
            // cannot afford.
            let color = role_color(&ctx, order.role);
            let scene = &mut ctx.scene;
            scene.level_line(y, color, true, LINE_WIDTH_PX, hovered, shown.held);
            scene.gutter_chip(y, color, &ctx.prices.axis(shown.level));
            let plate = account.plate_id(order.id);
            let text = order_tag_text(order, plate, shown.level, expanded, ctx.prices);
            let text = shown.told(text);
            // The ✕ is painted exactly when the press-side offers it —
            // one value, read twice, never two formulas.
            // A ghost until the broker confirms it as it stands.
            let sent = account.awaiting_ack(order.id) || shown.changing;
            scene.chip_tag(y, color, &text, open.is_some_and(|tag| tag.cancel), sent);

            // The order's own protective legs, and the handles for the ones
            // it does not have yet. Dashed, because they are a promise: they
            // arm on the fill and not before. They paint here, beside the
            // order, rather than after every order — an order's stop belongs
            // in that order's z-order, not above a later order's line.
            //
            // Revealed by the same two things that open the tag: the line
            // under the pointer, or the order's row hovered in the dock. An
            // always-visible pair of buttons beside every resting order would
            // bury the candles they sit on.
            self.draw_bracket_of(
                &mut ctx,
                BracketTarget::Order(order.id),
                true,
                hovered || expanded,
            );
        }

        // Whether the pointer is on the position's entry line or its tag —
        // written inside the block below, read by the bracket paint after
        // it, because the tag's rect is only known once it is drawn.
        let mut position_reveal = false;
        if let Some(position) = self.paper.account().venue().position().cloned() {
            let color = side_color(&ctx, position.side);
            let entry = position.avg_price.to_f64().unwrap_or_default();
            let entry_y = ctx.scale.y(entry);
            if ctx.in_range(entry_y) {
                let line_hovered = ctx.hovers_line(entry);
                let scene = &mut ctx.scene;
                scene.level_line(entry_y, color, false, POSITION_LINE_WIDTH_PX, false, false);
                scene.gutter_chip(entry_y, color, &ctx.prices.axis(position.avg_price));
                let on_axis = ctx.scale.inside_tags().is_none();
                let side_text = account.position_tag(on_axis).unwrap_or_default();
                let points = (account.venue().mark_price())
                    .map(|mark| position.open_points(mark))
                    .map(|open| {
                        let sign = open.cmp(&Decimal::ZERO);
                        let ink = quantick_appearance::paper::pnl_ink(theme, Token::Inset, sign);
                        (
                            account.pnl_compact(open, position.quantity),
                            theme.color(ink),
                        )
                    });
                let points = points.as_ref().map(|(text, ink)| (text.as_str(), *ink));
                let tag = ctx.scene.position_tag(entry_y, color, &side_text, points);
                let tag_rect = scene_painter::EguiRect::egui(tag);
                // The handles are revealed by the entry line or its tag —
                // the affordance behind "drag from the position line to
                // create".
                let over_tag = ctx
                    .pointer
                    .is_some_and(|pointer| tag_rect.expand(TAG_HOVER_SLACK_PX).contains(pointer));
                position_reveal = line_hovered || over_tag;
            }

            // Live legs on an open position: solid, because they are exits
            // that can fire on the next print.
            self.draw_bracket_of(&mut ctx, BracketTarget::Position, false, position_reveal);
        }

        if let Some(armed) = self.paper.desk.armed {
            let hint = format!(
                "click a price to place your {} {} - Esc cancels",
                side_word(armed.side),
                kind_word(armed.kind),
            );
            // Bottom-left: arming an entry with a position open is a
            // normal flow.
            ctx.scene.armed_hint(&hint);
        }

        // On top of every order line: the live aim.
        self.draw_cmd_preview(&mut ctx, aimed_here);
        let rows = ctx.scene.chip_rows().to_vec();
        let prims = ctx.scene.finish();
        scene_painter::paint_inside(painter, &prims, &palette);
        rows
    }

    /// The protection the aim is carrying, drawn beside it.
    ///
    /// Each chip says what its leg is worth once the order fills and the
    /// leg is hit, in money and in points (`aim_leg_text`) - a trader
    /// deciding whether a setup is worth taking is asking how much, not
    /// where; the price is on the gutter chip beside it. Under the ruler
    /// both levels sit the same distance from the pointer, so the pair *is*
    /// the 1:1 read. Under a strategy the whole ladder is drawn instead,
    /// every rung of it, before the click.
    pub(super) fn draw_aim_bracket(&self, ctx: &mut PaintCtx<'_>, preview: &CmdPreview) {
        if preview.bracket.is_empty() {
            return;
        }
        let laddered = preview.bracket.is_laddered();
        let pnl = self.paper.account().symbol_pnl();
        for part in preview.bracket.parts() {
            for (level, leg) in [
                (part.stop_loss, Leg::StopLoss),
                (part.take_profit, Leg::TakeProfit),
            ] {
                let Some(level) = level else { continue };
                let color = role_color(ctx, leg.role());
                let y = ctx.scale.y(level.to_f64().unwrap_or_default());
                if !ctx.in_range(y) {
                    continue;
                }
                let scene = &mut ctx.scene;
                scene.level_line(y, color, true, LINE_WIDTH_PX, false, false);
                scene.level_chip(y, color, &ctx.prices.axis(level), LevelState::Moving);
                // A ladder labels each rung with the slice it closes: "TP" on
                // three lines at three prices says nothing about which part
                // each one belongs to.
                let slice =
                    laddered.then(|| part.quantity.map_or_else(|| "all".into(), display_decimal));
                let aim = AimLeg {
                    leg,
                    side: preview.side,
                    entry: preview.price,
                    level,
                    quantity: part.quantity.or(preview.quantity),
                };
                let even = !laddered && preview.ruler_ticks > 0;
                let price = (ctx.scale.inside_tags()).map(|_| ctx.prices.axis(level));
                let text = aim_leg_text(&aim, price.as_deref(), slice.as_deref(), even, pnl);
                let paper = outlined_tag(ctx.theme, LevelState::Moving);
                ctx.scene.chip_tag(y, color, &text, false, paper);
            }
        }
    }

    /// Every rung of a laddered bracket, labelled with the slice it closes.
    ///
    /// Dashed like any protection that has not armed yet, and carrying the
    /// quantity because "TP" on three lines at three prices says nothing
    /// about which part each one belongs to. No handles and no `×`: a rung
    /// is the strategy's, not the pointer's.
    fn draw_ladder_rungs(
        &self,
        ctx: &mut PaintCtx<'_>,
        owner: BracketTarget,
        side: Side,
        reference: Decimal,
        rungs: Vec<ExitPart>,
    ) {
        let (account, gesture) = (self.paper.account(), &self.paper.desk.gesture);
        let pnl = account.symbol_pnl();
        let order = match owner {
            BracketTarget::Order(id) => Some(id),
            BracketTarget::Position => None,
        };
        for (index, part) in rungs.into_iter().enumerate() {
            for (level, leg) in [
                (part.stop_loss, Leg::StopLoss),
                (part.take_profit, Leg::TakeProfit),
            ] {
                let Some(level) = level else { continue };
                let color = role_color(ctx, leg.role());
                // The rung being hauled moves with the hand, exactly as a
                // whole bracket's leg does.
                let line = order.map_or(PaperDrag::None, |order| PaperDrag::Rung {
                    order,
                    index,
                    leg,
                });
                let Some(shown) = gesture.shown_level(line, Some(level), account) else {
                    continue;
                };
                let y = ctx.scale.y(shown.price);
                if !ctx.in_range(y) {
                    continue;
                }
                let hovered = ctx.hovers_line(shown.price);
                let scene = &mut ctx.scene;
                scene.level_line(y, color, true, LINE_WIDTH_PX, hovered, shown.held);
                scene.gutter_chip(y, color, &ctx.prices.axis(shown.level));
                let share = part.quantity.unwrap_or(Decimal::ZERO);
                let text = rung_tag_text(leg, side, reference, shown.level, share, pnl, ctx.prices);
                // The cross only where a press would take it: a rung of a
                // resting entry. A position's rungs are working orders by
                // then and carry their own.
                scene.chip_tag(y, color, &text, order.is_some() && !shown.held, false);
            }
        }
    }

    /// Both legs of one bracket owner, plus the labelled handles for the
    /// legs it does not have yet.
    ///
    /// One function for the position and for every working order: the
    /// grammar a trader learns on a position is the grammar that then works
    /// on an order, because it is the same code. `reveal` is whether the
    /// owner's own line or tag is under the pointer — the handles appear
    /// with it, since an always-visible pair of buttons beside every
    /// resting order would bury the candles they sit on.
    fn draw_bracket_of(
        &self,
        ctx: &mut PaintCtx<'_>,
        owner: BracketTarget,
        pending: bool,
        reveal: bool,
    ) {
        let Some((side, reference, bracket, size)) = self.paper.account().bracket_owner(owner)
        else {
            return;
        };
        // A ladder's rungs are several prices and none of them is amendable
        // by a drag: the numbers belong to the strategy that shaped them.
        // They are drawn — an order the trader protected must never look
        // naked — and then this function stops, so no handle is offered that
        // would replace the whole ladder with one level.
        if bracket.is_laddered() {
            let rungs = owner.rung_parts(&bracket, size);
            self.draw_ladder_rungs(ctx, owner, side, reference, rungs);
            return;
        }
        for leg in [Leg::StopLoss, Leg::TakeProfit] {
            self.draw_bracket_leg(
                ctx,
                &LegPaint {
                    owner,
                    owner_ref: self.paper.account().venue_ref(owner),
                    leg,
                    side,
                    reference,
                    quantity: size,
                    level: leg.level(bracket),
                    other_level: leg.other(bracket),
                    pending,
                },
            );
        }
        if self.paper.desk.gesture.drag != PaperDrag::None {
            return;
        }
        let reference_y = ctx.scale.y(reference.to_f64().unwrap_or_default());
        if !ctx.in_range(reference_y) {
            return;
        }
        let center = clamp_tag_center(reference_y, ctx.chart_rect.top(), ctx.chart_rect.bottom());
        // Each handle sits on its leg's *price* side of the reference,
        // mapped through the chart's orientation: upside down the TP handle
        // keeps pointing at take-profit prices instead of trading places
        // with the stop's — the same price-not-pixels rule
        // `decide_pending_leg` follows.
        let flip = ctx.scale.is_inverted();
        let missing = [Leg::StopLoss, Leg::TakeProfit]
            .into_iter()
            .filter(|leg| leg_level(self.paper.account(), owner, *leg, bracket).is_none());
        let over_handle = ctx.pointer.is_some_and(|pointer| {
            missing.clone().any(|leg| {
                bracket_handle_rect(ctx.tag_right, center, leg.sits_above_entry(side) != flip)
                    .contains(pointer)
            })
        });
        if !handles_visible(ctx.pointer, reveal, over_handle) {
            return;
        }
        for leg in missing {
            let rect =
                bracket_handle_rect(ctx.tag_right, center, leg.sits_above_entry(side) != flip);
            let color = role_color(ctx, leg.role());
            let rect = scene_painter::flow_rect(rect);
            ctx.scene.bracket_handle(rect, leg.word(), color);
        }
    }

    /// One protective leg: its resting line and tag, the drag that reprices
    /// it, or — while a create-drag runs and the leg does not exist yet —
    /// the dashed preview of where release would put it. The tag gains the
    /// live R:R read once both legs are known, which is what turns the drag
    /// into a decision. The words are the desk's (`leg_tag_text`); the open
    /// form is this frame's [`TagKey::Leg`] answer, so the ✕ is pressable
    /// exactly while it is painted.
    fn draw_bracket_leg(&self, ctx: &mut PaintCtx<'_>, paint: &LegPaint) {
        let line = PaperDrag::Leg {
            owner: paint.owner,
            leg: paint.leg,
        };
        let gesture = &self.paper.desk.gesture;
        let Some(shown) = gesture.shown_level(line, paint.level, self.paper.account()) else {
            return;
        };
        let y = ctx.scale.y(shown.price);
        if !ctx.in_range(y) {
            return;
        }
        let dragging = shown.held;
        let creating = dragging && paint.level.is_none();
        let hovered = ctx.hovers_line(shown.price);
        let (line, shown) = (shown, shown.level);
        let promised = paint.pending || line.changing;
        let color = role_color(ctx, paint.leg.role());
        let outlined = outlined_tag(ctx.theme, state_of(dragging));
        let scene = &mut ctx.scene;
        // Dashed while it is being created (it is not placed yet) and while
        // it rides an unfilled order (it is a promise that arms on the
        // fill) or the broker has not confirmed it there. Solid only once it
        // is a live exit on an open position.
        scene.level_line(
            y,
            color,
            creating || promised,
            LINE_WIDTH_PX,
            hovered,
            dragging,
        );
        // A leg under the hand wears the paper plate on a light chart.
        scene.level_chip(y, color, &ctx.prices.axis(shown), state_of(dragging));
        let open = gesture.open_tag(TagKey::Leg(paint.owner, paint.leg));
        let pnl = self.paper.account().symbol_pnl();
        let prices = (ctx.prices, ctx.scale.inside_tags().is_none());
        let text = line.told(leg_tag_text(
            paint,
            shown,
            open.is_some(),
            dragging,
            pnl,
            prices,
        ));
        let close = open.is_some_and(|tag| tag.cancel);
        scene.chip_tag(y, color, &text, close, promised || outlined);
    }

    /// The cmd-trading preview: a dashed line at the aimed price out to the
    /// right edge, its label beside the cursor and the exact price on the
    /// gutter, so the trader reads what this click places before it commits.
    pub(crate) fn draw_cmd_preview(&self, ctx: &mut PaintCtx<'_>, aimed_here: bool) {
        if self.paper.desk.gesture.cmd_preview.is_none() {
            return;
        }
        // Lay out against the area the input aims in: the whole plot, the
        // tape lane included, because the lane reads the same price axis
        // and in tape only it is the plot. The label is no click target —
        // the held key is — so riding over the lane promises nothing the
        // press cannot keep.
        let band = ctx.chart_rect;
        // The aim belongs to the pane that made it; every other pane of
        // the split paints only its echo. The desk decides which.
        // The label rides the hand's own row, whole across the seam.
        let axis = Axis(if aimed_here { ctx.hand } else { ctx.scale });
        let desk = &self.paper.desk;
        let preview = match desk.aim_paint(bounds(band), aimed_here, &axis) {
            Some(AimPaint::Full(preview)) => preview,
            Some(AimPaint::Echo { side, y, price }) => {
                let color = side_color(ctx, side);
                let band = scene_painter::flow_rect(band);
                let price = ctx.prices.axis(price);
                return ctx.scene.aim_echo(band, y, color, &price);
            }
            None => return,
        };
        let (account, own) = (self.paper.account(), ctx.scale == ctx.hand);
        let row = desk.aim_row(bounds(band), account.tick(), &Axis(ctx.scale), own);
        let color = side_color(ctx, preview.side);
        let (start, end, label) = cmd_preview_layout(band, ctx.axis_x, pos(preview.pointer));
        let route = account.route_kind();
        let text = aim_label(route, preview.side, preview.kind, preview.quantity);
        let price = ctx.prices.axis(preview.price);
        let label = scene_painter::flow_rect(label);
        ctx.scene
            .aim([start.x, end.x], (label, &text), color, (row, &price));
        self.draw_aim_bracket(ctx, &preview);
        // The wheel is an invisible affordance, and with no strategy armed
        // it is the only path to a stop. One faint line under the aim's own
        // label says so - at the pointer, at the moment it matters - and it
        // erases itself the first time the wheel is rolled, so a trader who
        // knows never reads it twice.
        // Under the label the press was laid out against: the same band, the
        // same pointer, so the same rect.
        if preview.bracket.is_empty() && !desk.ruler.rolled {
            ctx.scene.wheel_hint(label);
        }
    }
}

/// A paper line's colour by its role: accent for an entry waiting to trade; a
/// stop is an exit at a loss and a target one at a gain, whatever side the
/// trade is.
fn role_color(ctx: &PaintCtx<'_>, role: OrderRole) -> PremultipliedRgba {
    ctx.color(match role {
        OrderRole::Entry => Token::Accent,
        OrderRole::StopLoss => Token::Sell,
        OrderRole::TakeProfit => Token::Buy,
    })
}

fn side_color(ctx: &PaintCtx<'_>, side: Side) -> PremultipliedRgba {
    ctx.color(match side {
        Side::Buy => Token::Buy,
        Side::Sell => Token::Sell,
    })
}

/// A leg under the hand wears the paper plate on a light chart.
fn state_of(dragging: bool) -> LevelState {
    if dragging {
        LevelState::Moving
    } else {
        LevelState::Resting
    }
}
