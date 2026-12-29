//! The trading lock's price-axis marks on one tab: where they stand, how they
//! draw, and the axis menu's section that changes how.
//!
//! The prices are the lock's (`quantick_paper::trading_lock::mark`): from the
//! open position, else from an entry of the ticket's quantity at the last
//! price. This module turns them into a [`MarkScene`] the window paints as
//! given, and into the axis menu's day-lock section. Display choices are the
//! account's; a choice made here is queued as a shared setting
//! ([`TabPaper::take_shared`]) so the host fans it out to every tab and
//! remembers it, exactly as a named call does.
//!
//! The look the trader approved: a small tick at the axis edge, red for the
//! lock and dark with a ring for break-even; hovering one shows a price plate
//! and a tag; dashed, the mark runs across the pane with its plate and tag
//! always shown; a mark off screen pins to the pane edge with a small arrow
//! toward it; flat, every mark is drawn fainter.

use std::borrow::BorrowMut;

use quantick_chart::geometry::{PixelRect, PriceScale};
use quantick_chart::style::PremultipliedRgba;
use quantick_chart_interaction::pane::LockMarkPick;
use quantick_chart_interaction::pane_menu::{Entry, LockMarkFact, lock_mark_entries};
use quantick_drawings::{
    Align, Align2, FontSpec, MarkScene, MarkShape, Px, PxRect, Stroke, TextMetrics,
};
use quantick_engine::display::display_decimal;
use quantick_paper::PaperAccount;
use quantick_paper::format::Prices;
use quantick_paper::trading_lock::{LockMarks, MarkDisplay, SideMarks};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;

use super::{SharedChange, TabPaper};

/// The lock mark's red, on a light and on a dark chart. Never gold or orange:
/// the lock is a loss.
const LOCK_RED: [PremultipliedRgba; 2] = [
    PremultipliedRgba::from_rgb(0xc8, 0x31, 0x31),
    PremultipliedRgba::from_rgb(0xe0, 0x52, 0x52),
];
/// The break-even mark's ink: near-black on a light chart, near-white on a
/// dark one. Zero is neither a loss nor a gain, so it takes no side colour.
const BREAK_EVEN_INK: [PremultipliedRgba; 2] = [
    PremultipliedRgba::from_rgb(0x1f, 0x29, 0x37),
    PremultipliedRgba::from_rgb(0xd1, 0xd5, 0xdb),
];
/// The ring's inside, the chart's own ground, so the ring reads hollow.
const RING_FILL: [PremultipliedRgba; 2] = [
    PremultipliedRgba::from_rgb(0xff, 0xff, 0xff),
    PremultipliedRgba::from_rgb(0x11, 0x18, 0x27),
];
/// Text on a mark's plate or tag.
const PLATE_INK: [PremultipliedRgba; 2] = [
    PremultipliedRgba::from_rgb(0xff, 0xff, 0xff),
    PremultipliedRgba::from_rgb(0x11, 0x18, 0x27),
];
/// How much of its colour a flat account's mark keeps: what an entry would
/// face, not what a position faces.
const FLAT_OPACITY: f32 = 0.5;
/// The tick: its length along the axis edge and its thickness.
const TICK_LEN_PX: f32 = 14.0;
const TICK_THICK_PX: f32 = 3.0;
/// Gap between the tick and the axis's outer edge.
const TICK_INSET_PX: f32 = 2.0;
/// The break-even tick's ring, at the tick's inner end.
const RING_RADIUS_PX: f32 = 3.5;
const RING_STROKE_PX: f32 = 1.5;
/// The arrow of a mark pinned to the pane edge: its width and height.
const ARROW_W_PX: f32 = 7.0;
const ARROW_H_PX: f32 = 5.0;
/// How far inside the pane a pinned mark sits.
const PIN_INSET_PX: f32 = 6.0;
/// The dashed line's stroke and rhythm (the order lines' 4/4, longer).
const DASH_STROKE_PX: f32 = 1.5;
/// The rim around break-even's line and plates.
const HALO_PX: f32 = 1.0;
const DASH_PX: f32 = 6.0;
const GAP_PX: f32 = 4.0;
/// How near the pointer must come to a mark's height on the axis to hover it.
const HOVER_BAND_PX: f32 = 6.0;
/// The plate's and the tag's text size, the gutter chips' 11 px.
const LABEL_PX: f32 = 11.0;
const PLATE_PAD_X_PX: f32 = 3.0;
const PLATE_PAD_Y_PX: f32 = 1.0;
/// The tag's distance from the pane's left edge (dashed) or the axis (hover).
const TAG_MARGIN_PX: f32 = 8.0;

/// The pane's geometry and the pointer, as the window hands them over.
#[derive(Debug, Clone, Copy)]
pub struct MarkFrame<'a> {
    /// The candles' plot.
    pub chart: PxRect,
    /// The price axis beside it.
    pub gutter: PxRect,
    pub scale: &'a PriceScale,
    /// The scale under the price tags, which a hover there reads.
    pub axis: &'a PriceScale,
    /// Where the pointer is, anywhere in the window.
    pub pointer: Option<Px>,
    /// Whether the chart is dark.
    pub dark: bool,
}

/// Which mark, for its colour and its words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Lock,
    BreakEven,
}

impl<A: BorrowMut<PaperAccount>> TabPaper<A> {
    /// Where the lock's marks stand on this tab; see the module docs.
    #[must_use]
    pub fn lock_marks(&self) -> Option<LockMarks> {
        let account = self.core();
        account.lock_marks(self.desk.entry_quantity(account))
    }

    /// The marks as `frame` shows them, in painting order; empty when none
    /// stands. The order-hover capture hook opens every plate too.
    #[must_use]
    pub fn lock_mark_scene(&self, frame: &MarkFrame<'_>, fonts: &dyn TextMetrics) -> MarkScene {
        let mut scene = MarkScene::default();
        if let Some(marks) = self.lock_marks() {
            let forced = self.desk.gesture.order_hover_force;
            paint(&mut scene, &marks, self.core(), frame, fonts, forced);
        }
        scene
    }

    /// The heights the marks take on the price axis of `scale`: a round number
    /// there gives way, as it does under a price tag.
    pub fn lock_mark_rows(&self, scale: PriceScale) -> impl Iterator<Item = f32> + use<A> {
        let display = self.core().lock_mark();
        let sides = self.lock_marks().into_iter().flat_map(|marks| marks.sides);
        let prices = sides.flat_map(move |side| shown(side, display));
        prices.map(move |(_, price, _)| stand(price, &scale).0)
    }

    /// The price axis menu's day-lock section; empty while no mark stands.
    #[must_use]
    pub fn lock_mark_menu(&self) -> Vec<Entry> {
        self.lock_marks()
            .map(|marks| lock_mark_entries(&menu_fact(&marks, self.core())))
            .unwrap_or_default()
    }

    /// Apply one choice from the axis menu, and queue it for every tab and
    /// the sidecar.
    pub fn pick_lock_mark(&mut self, pick: LockMarkPick) {
        let mut display = self.core().lock_mark();
        match pick {
            LockMarkPick::LockDashed(on) => display.lock_dashed = on,
            LockMarkPick::BreakEven(on) => display.break_even = on,
            LockMarkPick::BreakEvenDashed(on) => display.break_even_dashed = on,
        }
        self.core_mut().set_lock_mark(display);
        self.share_later(SharedChange::LockMark);
    }
}

/// The section's headings, worded from the marks.
fn menu_fact(marks: &LockMarks, account: &PaperAccount) -> LockMarkFact {
    let (display, prices) = (account.lock_mark(), account.prices());
    let lock_heading = if marks.locked {
        "DAY LOCK \u{b7} the day is locked".to_owned()
    } else if marks.sides.iter().all(|side| side.lock.is_none()) {
        "DAY LOCK \u{b7} the limit is reached".to_owned()
    } else {
        heading("DAY LOCK", marks, Kind::Lock, prices)
    };
    let break_even_heading = display.break_even.then(|| {
        if marks.sides.iter().any(|side| side.break_even.is_some()) {
            heading("BREAK-EVEN", marks, Kind::BreakEven, prices)
        } else {
            "BREAK-EVEN \u{b7} the day is at zero".to_owned()
        }
    });
    LockMarkFact {
        lock_heading,
        lock_dashed: display.lock_dashed,
        break_even: display.break_even,
        break_even_heading,
        break_even_dashed: display.break_even_dashed,
    }
}

/// `<WHAT> · <price>[ / <price>] · <n> pts away with <qty>`.
fn heading(what: &str, marks: &LockMarks, kind: Kind, prices: Prices) -> String {
    let levels: Vec<Decimal> = marks
        .sides
        .iter()
        .filter_map(|side| price_of(side, kind))
        .collect();
    let listed: Vec<String> = (levels.iter().map(|price| prices.average(*price))).collect();
    let away = levels
        .first()
        .map_or(Decimal::ZERO, |price| marks.distance(*price));
    format!(
        "{what} \u{b7} {} \u{b7} {} pts away with {}",
        listed.join(" / "),
        display_decimal(away),
        display_decimal(marks.quantity),
    )
}

fn price_of(side: &quantick_paper::trading_lock::SideMarks, kind: Kind) -> Option<Decimal> {
    match kind {
        Kind::Lock => side.lock,
        Kind::BreakEven => side.break_even,
    }
}

/// The marks of one side `display` shows, in painting order: which, its price
/// and whether it is dashed.
fn shown(side: SideMarks, display: MarkDisplay) -> impl Iterator<Item = (Kind, Decimal, bool)> {
    let break_even = side.break_even.filter(|_| display.break_even);
    let marks = [
        (Kind::BreakEven, break_even, display.break_even_dashed),
        (Kind::Lock, side.lock, display.lock_dashed),
    ];
    (marks.into_iter()).filter_map(|(kind, price, dashed)| Some((kind, price?, dashed)))
}

/// The height a mark at `price` stands at, and whether it is pinned to the pane
/// edge it lies beyond: `true` to the top one.
fn stand(price: Decimal, scale: &PriceScale) -> (f32, Option<bool>) {
    let (top, bottom) = scale.rows();
    let y = scale.y(price.to_f64().unwrap_or_default());
    if y < top {
        (top + PIN_INSET_PX, Some(true))
    } else if y > bottom {
        (bottom - PIN_INSET_PX, Some(false))
    } else {
        (y, None)
    }
}

fn paint(
    scene: &mut MarkScene,
    marks: &LockMarks,
    account: &PaperAccount,
    frame: &MarkFrame<'_>,
    fonts: &dyn TextMetrics,
    forced: bool,
) {
    let theme = usize::from(frame.dark);
    let (display, prices) = (account.lock_mark(), account.prices());
    for side in &marks.sides {
        for (kind, price, dashed) in shown(*side, display) {
            let mark = Mark {
                kind,
                price,
                prices,
                dashed,
                tag: tag_text(marks, side.long, kind),
                ink: fade(
                    match kind {
                        Kind::Lock => LOCK_RED[theme],
                        Kind::BreakEven => BREAK_EVEN_INK[theme],
                    },
                    marks.position,
                ),
                plate_ink: PLATE_INK[theme],
                ring_fill: RING_FILL[theme],
                // The theme says what the axis is, not the plot: Light's
                // order-flow plot is dark. A rim of the ring's colour keeps
                // break-even's near-black ink readable on either.
                halo: (kind == Kind::BreakEven).then(|| fade(RING_FILL[theme], marks.position)),
            };
            mark.paint(scene, frame, fonts, forced);
        }
    }
}

/// What the tag says: the mark, and while flat which entry it measures.
fn tag_text(marks: &LockMarks, long: bool, kind: Kind) -> String {
    let mut text = match kind {
        Kind::Lock => format!("day lock \u{b7} -{}", display_decimal(marks.limit_points)),
        Kind::BreakEven => "break-even \u{b7} day back to 0".to_owned(),
    };
    if !marks.position {
        let way = if long { "long" } else { "short" };
        text.push_str(&format!(
            " \u{b7} if {way} {}",
            display_decimal(marks.quantity)
        ));
    }
    text
}

/// A flat account's mark keeps part of its colour; premultiplied channels
/// scale together.
fn fade(color: PremultipliedRgba, position: bool) -> PremultipliedRgba {
    if position {
        return color;
    }
    let [r, g, b, a] = color.to_array();
    // A byte times a fraction below one stays a byte.
    let scale = |channel: u8| (f32::from(channel) * FLAT_OPACITY).round() as u8;
    PremultipliedRgba::from_premultiplied([scale(r), scale(g), scale(b), scale(a)])
}

/// One mark, ready to paint.
struct Mark {
    kind: Kind,
    price: Decimal,
    prices: Prices,
    dashed: bool,
    tag: String,
    ink: PremultipliedRgba,
    plate_ink: PremultipliedRgba,
    ring_fill: PremultipliedRgba,
    /// A rim around what break-even draws over the plot.
    halo: Option<PremultipliedRgba>,
}

impl Mark {
    fn paint(
        &self,
        scene: &mut MarkScene,
        frame: &MarkFrame<'_>,
        fonts: &dyn TextMetrics,
        forced: bool,
    ) {
        let chart = frame.chart;
        let (y, pinned) = stand(self.price, frame.scale);
        // Beside a closed axis the marks stand inside the plot, where its tags do.
        let gutter = frame.gutter;
        let (axis_left, axis_right) = (frame.scale).tag_column(gutter.min.x, gutter.max.x);
        let tick_right = axis_right - TICK_INSET_PX;
        let tick_left = tick_right - TICK_LEN_PX;
        if let Some(up) = pinned {
            self.tick(scene, tick_left, tick_right, y);
            let tip = if up { y - ARROW_H_PX } else { y + ARROW_H_PX };
            let x = tick_left - 2.0 - ARROW_W_PX / 2.0;
            scene.add(MarkShape::convex_polygon(
                vec![
                    Px::new(x - ARROW_W_PX / 2.0, y),
                    Px::new(x + ARROW_W_PX / 2.0, y),
                    Px::new(x, tip),
                ],
                self.ink,
                Stroke::NONE,
            ));
            return;
        }
        let axis_y = frame.axis.y(self.price.to_f64().unwrap_or_default());
        let hovered = forced
            || frame.pointer.is_some_and(|pointer| {
                pointer.x >= axis_left
                    && pointer.x <= axis_right
                    && (pointer.y - axis_y).abs() <= HOVER_BAND_PX
            });
        if self.dashed {
            let line = [Px::new(chart.min.x, y), Px::new(chart.max.x, y)];
            if let Some(halo) = self.halo {
                let rim = Stroke::new(DASH_STROKE_PX + 2.0 * HALO_PX, halo);
                scene.add(MarkShape::dashed_line(&line, rim, DASH_PX, GAP_PX));
            }
            let stroke = Stroke::new(DASH_STROKE_PX, self.ink);
            scene.add(MarkShape::dashed_line(&line, stroke, DASH_PX, GAP_PX));
            let font = FontSpec::proportional(LABEL_PX);
            let size = fonts.size(&self.tag, font);
            let left = chart.min.x + TAG_MARGIN_PX;
            self.plate(
                scene,
                left,
                y - 3.0 - size.y / 2.0 - PLATE_PAD_Y_PX,
                &self.tag,
                font,
                fonts,
            );
        } else {
            self.tick(scene, tick_left, tick_right, y);
            if hovered {
                let font = FontSpec::proportional(LABEL_PX);
                let size = fonts.size(&self.tag, font);
                let right = chart.max.x.min(axis_left);
                let left = right - TAG_MARGIN_PX - size.x - 2.0 * PLATE_PAD_X_PX;
                self.plate(scene, left, y, &self.tag, font, fonts);
            }
        }
        if self.dashed || hovered {
            let price = self.prices.axis(self.price);
            let font = FontSpec::monospace(LABEL_PX);
            let closed = frame.scale.inside_tags().is_some();
            // Never into the time row under the plot, as no price tag hangs there, nor
            // the half of its border painted outside it.
            let border = if closed || self.halo.is_some() {
                HALO_PX
            } else {
                0.0
            };
            let half = fonts.size(&price, font).y / 2.0 + PLATE_PAD_Y_PX + border / 2.0;
            let y = y.min(frame.scale.rows().1 - half);
            if closed {
                let left = axis_right - fonts.size(&price, font).x - 2.0 * PLATE_PAD_X_PX;
                self.outlined().plate(scene, left, y, &price, font, fonts);
            } else {
                let left = axis_left + PLATE_PAD_X_PX;
                self.plate(scene, left, y, &price, font, fonts);
            }
        }
    }

    /// This mark with its plate outlined on the axis's ground: beside a closed
    /// axis the last price is the one filled price tag.
    fn outlined(&self) -> Self {
        Self {
            tag: String::new(),
            ink: self.ring_fill,
            plate_ink: self.ink,
            halo: Some(self.ink),
            ..*self
        }
    }

    /// The tick at the axis's outer edge; break-even's carries its ring.
    fn tick(&self, scene: &mut MarkScene, left: f32, right: f32, y: f32) {
        let half = TICK_THICK_PX / 2.0;
        scene.add(MarkShape::Rect {
            rect: PixelRect {
                left,
                right,
                top: y - half,
                bottom: y + half,
            },
            rounding_px: 0.0,
            fill: self.ink,
            stroke: Stroke::NONE,
        });
        if self.kind == Kind::BreakEven {
            scene.add(MarkShape::Circle {
                center: Px::new(left, y),
                radius_px: RING_RADIUS_PX,
                fill: self.ring_fill,
                stroke: Stroke::new(RING_STROKE_PX, self.ink),
            });
        }
    }

    /// `text` on a plate of the mark's colour, its left edge at `left` and
    /// centred on `y`.
    fn plate(
        &self,
        scene: &mut MarkScene,
        left: f32,
        y: f32,
        text: &str,
        font: FontSpec,
        fonts: &dyn TextMetrics,
    ) {
        let size = fonts.size(text, font);
        let half = size.y / 2.0 + PLATE_PAD_Y_PX;
        scene.add(MarkShape::Rect {
            rect: PixelRect {
                left,
                right: left + size.x + 2.0 * PLATE_PAD_X_PX,
                top: y - half,
                bottom: y + half,
            },
            rounding_px: 2.0,
            fill: self.ink,
            stroke: self
                .halo
                .map_or(Stroke::NONE, |halo| Stroke::new(HALO_PX, halo)),
        });
        scene.add(MarkShape::Text {
            at: Px::new(left + PLATE_PAD_X_PX, y),
            anchor: Align2([Align::Min, Align::Center]),
            text: text.to_owned(),
            font,
            color: self.plate_ink,
            on_plate: true,
        });
    }
}
