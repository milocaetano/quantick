//! The paint list one frame of the layer builds: the few primitives it paints,
//! each pushed in paint order and handed to the window's one scene painter.

use std::cell::RefCell;

use quantick_appearance::{FontRole, Token};
use quantick_engine::Side;
use quantick_appearance::scene::{Align, Ink, ScenePrim, Stroke, TextRun};

/// The box `[left, top, right, bottom]` spanning two corners given as the
/// painter's `from_min_max` takes them.
pub(super) const fn rect(left: f32, top: f32, right: f32, bottom: f32) -> [f32; 4] {
    [left, top, right, bottom]
}

/// Every primitive a frame pushed, in paint order.
#[derive(Debug, Default)]
pub struct Sink(RefCell<Vec<ScenePrim>>);

impl Sink {
    pub(super) fn fill(&self, bounds: [f32; 4], radius: f32, ink: impl Into<Ink>) {
        self.push(ScenePrim::Rect(bounds, radius, ink.into()));
    }

    pub(super) fn outline(&self, bounds: [f32; 4], radius: f32, width: f32, ink: impl Into<Ink>) {
        let stroke = Stroke {
            width,
            ink: ink.into(),
        };
        self.push(ScenePrim::RectStroke(bounds, radius, stroke));
    }

    pub(super) fn segment(&self, from: [f32; 2], to: [f32; 2], width: f32, ink: impl Into<Ink>) {
        let stroke = Stroke {
            width,
            ink: ink.into(),
        };
        self.push(ScenePrim::Segment([from, to], stroke));
    }

    pub(super) fn text(
        &self,
        at: [f32; 2],
        align: Align,
        text: String,
        (font, size): (FontRole, f32),
        ink: impl Into<Ink>,
    ) {
        self.push(ScenePrim::Text(TextRun {
            at,
            text,
            ink: ink.into(),
            align,
            font,
            size,
        }));
    }

    fn push(&self, prim: ScenePrim) {
        self.0.borrow_mut().push(prim);
    }

    /// The frame's paint list, leaving the sink empty.
    pub(super) fn take(&self) -> Vec<ScenePrim> {
        std::mem::take(&mut *self.0.borrow_mut())
    }
}

/// The theme role a side's colour is.
pub(super) const fn side_token(side: Side) -> Token {
    match side {
        Side::Buy => Token::Buy,
        Side::Sell => Token::Sell,
    }
}

/// The theme role of the ink lightened to read on that side's colour.
pub(super) const fn side_ink(side: Side) -> Token {
    match side {
        Side::Buy => Token::BuyInk,
        Side::Sell => Token::SellInk,
    }
}
