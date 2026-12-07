//! A layer's glyph in the header capsule, as scene prims in its own drawing
//! box: a small copy of what the layer draws. Lit, it fills its marks; off, it
//! is outlined and slashed, so on and off survive a greyscale reading.

use quantick_appearance::Token;
use quantick_appearance::scene::{Ink, ScenePrim, Stroke};

use super::{GlyphInk, LayerToggle};

/// Side of a glyph's drawing box, the unit its shapes are written in.
pub const GLYPH_BOX: f32 = 16.0;
/// The slash through a glyph switched off by hand, corner to corner.
const SLASH_PX: f32 = 1.8;

/// Draws in the box from its top-left corner, in one ink: filled while lit.
struct Pen {
    prims: Vec<ScenePrim>,
    ink: Token,
    filled: bool,
}

impl Pen {
    fn stroke(&self, width: f32) -> Stroke {
        Stroke {
            width,
            ink: self.ink.into(),
        }
    }

    fn line(&mut self, from: [f32; 2], to: [f32; 2]) {
        self.prims
            .push(ScenePrim::Segment([from, to], self.stroke(1.0)));
    }

    fn dot(&mut self, at: [f32; 2], radius: f32) {
        self.prims.push(if self.filled {
            ScenePrim::Circle(at, radius, self.ink.into())
        } else {
            ScenePrim::Ring(at, radius, self.stroke(1.0))
        });
    }

    fn outline(&mut self, [x, y, width, height]: [f32; 4]) {
        let bounds = [x, y, x + width, y + height];
        self.prims
            .push(ScenePrim::RectStroke(bounds, 1.0, self.stroke(1.0)));
    }

    /// A band of the given strength, drawn only while the glyph is lit.
    fn band(&mut self, [x, y, width, height]: [f32; 4], strength: f32) {
        if self.filled {
            let bounds = [x, y, x + width, y + height];
            self.prims
                .push(ScenePrim::Rect(bounds, 0.0, Ink::Token(self.ink, strength)));
        }
    }
}

/// `toggle`'s glyph in `ink`, in a [`GLYPH_BOX`]-wide box from its corner.
#[must_use]
pub fn prims(toggle: LayerToggle, ink: GlyphInk) -> Vec<ScenePrim> {
    let lit = ink == GlyphInk::Lit;
    let mut pen = Pen {
        prims: Vec::new(),
        ink: if lit { Token::TextPrimary } else { Token::Off },
        filled: lit,
    };
    match toggle {
        // Three circles: the prints themselves.
        LayerToggle::Bubbles | LayerToggle::TapeBubbles => {
            pen.dot([5.0, 9.5], 3.2);
            pen.dot([10.5, 4.5], 2.1);
            pen.dot([11.5, 11.0], 1.3);
        }
        // A block with three fading bands: the book's rows.
        LayerToggle::Heatmap | LayerToggle::TapeHeatmap => {
            pen.band([1.5, 1.5, 12.0, 3.0], 1.0);
            pen.band([1.5, 6.0, 12.0, 3.0], 0.45);
            pen.band([1.5, 10.5, 12.0, 3.0], 0.2);
            pen.outline([1.5, 1.5, 12.0, 12.0]);
        }
        // A candle split in two columns of ticks: the footprint inside a bar.
        LayerToggle::Footprint => {
            pen.line([7.5, 1.0], [7.5, 14.0]);
            pen.outline([3.0, 2.5, 9.0, 10.0]);
            for y in [5.0, 7.5, 10.0] {
                pen.line([4.5, y], [6.0, y]);
                pen.line([9.0, y], [10.5, y]);
            }
        }
        // Four narrow columns: the strip beside the price axis.
        LayerToggle::LiveStrip => {
            for x in [3.0, 6.0, 9.0, 12.0] {
                pen.line([x, 2.0], [x, 14.0]);
            }
        }
    }
    if !lit {
        let slash = ScenePrim::Segment([[2.0, 14.0], [14.0, 2.0]], pen.stroke(SLASH_PX));
        pen.prims.push(slash);
    }
    pen.prims
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slashes(prims: &[ScenePrim]) -> usize {
        let slash = |prim: &&ScenePrim| matches!(prim, ScenePrim::Segment(_, line) if line.width == SLASH_PX);
        prims.iter().filter(slash).count()
    }

    #[test]
    fn a_lit_glyph_fills_in_the_primary_ink_and_has_no_slash() {
        for toggle in LayerToggle::ALL {
            let prims = prims(toggle, GlyphInk::Lit);
            assert_eq!(slashes(&prims), 0, "{toggle:?}");
            assert!(
                !prims.iter().any(|prim| matches!(prim, ScenePrim::Ring(..))),
                "{toggle:?}"
            );
        }
        let bubbles = prims(LayerToggle::Bubbles, GlyphInk::Lit);
        let lit = Ink::from(Token::TextPrimary);
        assert!(
            bubbles
                .iter()
                .all(|prim| matches!(prim, ScenePrim::Circle(_, _, ink) if *ink == lit))
        );
        assert_eq!(bubbles.len(), 3);
    }

    #[test]
    fn an_off_glyph_shows_rings_and_one_slash_corner_to_corner() {
        for toggle in LayerToggle::ALL {
            let prims = prims(toggle, GlyphInk::Off);
            assert_eq!(slashes(&prims), 1, "{toggle:?}");
            let slash = Stroke {
                width: SLASH_PX,
                ink: Token::Off.into(),
            };
            let last = ScenePrim::Segment([[2.0, 14.0], [14.0, 2.0]], slash);
            assert_eq!(prims.last(), Some(&last), "{toggle:?} ends on the slash");
        }
        let bubbles = prims(LayerToggle::TapeBubbles, GlyphInk::Off);
        let rings = bubbles
            .iter()
            .filter(|prim| matches!(prim, ScenePrim::Ring(..)));
        assert_eq!(rings.count(), 3);
    }

    #[test]
    fn heatmap_bands_fade_and_appear_only_while_lit() {
        let bands = |ink| {
            prims(LayerToggle::Heatmap, ink)
                .into_iter()
                .filter_map(|prim| match prim {
                    ScenePrim::Rect(_, _, Ink::Token(Token::TextPrimary, strength)) => {
                        Some(strength)
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(bands(GlyphInk::Lit), [1.0, 0.45, 0.2]);
        assert!(bands(GlyphInk::Off).is_empty());
        let off = prims(LayerToggle::TapeHeatmap, GlyphInk::Off);
        assert!(!off.iter().any(|prim| matches!(prim, ScenePrim::Rect(..))));
        assert!(
            off.iter()
                .any(|prim| matches!(prim, ScenePrim::RectStroke(..))),
            "the block's outline stays"
        );
    }
}
