use super::*;

fn slashes(prims: &[ScenePrim]) -> usize {
    let slash =
        |prim: &&ScenePrim| matches!(prim, ScenePrim::Segment(_, line) if line.width == SLASH_PX);
    prims.iter().filter(slash).count()
}

#[test]
fn a_lit_glyph_fills_in_the_primary_ink_and_has_no_slash() {
    for toggle in LayerToggle::ALL {
        let prims = prims(toggle, GlyphInk::Lit, None);
        assert_eq!(slashes(&prims), 0, "{toggle:?}");
        assert!(
            !prims.iter().any(|prim| matches!(prim, ScenePrim::Ring(..))),
            "{toggle:?}"
        );
    }
    let bubbles = prims(LayerToggle::Bubbles, GlyphInk::Lit, None);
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
        let prims = prims(toggle, GlyphInk::Off, None);
        assert_eq!(slashes(&prims), 1, "{toggle:?}");
        let slash = Stroke {
            width: SLASH_PX,
            ink: Token::Off.into(),
        };
        let last = ScenePrim::Segment([[2.0, 14.0], [14.0, 2.0]], slash);
        assert_eq!(prims.last(), Some(&last), "{toggle:?} ends on the slash");
    }
    let bubbles = prims(LayerToggle::TapeBubbles, GlyphInk::Off, None);
    let rings = bubbles
        .iter()
        .filter(|prim| matches!(prim, ScenePrim::Ring(..)));
    assert_eq!(rings.count(), 3);
}

#[test]
fn heatmap_bands_fade_and_appear_only_while_lit() {
    let bands = |ink| {
        prims(LayerToggle::Heatmap, ink, None)
            .into_iter()
            .filter_map(|prim| match prim {
                ScenePrim::Rect(_, _, Ink::Token(Token::TextPrimary, strength)) => Some(strength),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(bands(GlyphInk::Lit), [1.0, 0.45, 0.2]);
    assert!(bands(GlyphInk::Off).is_empty());
    let off = prims(LayerToggle::TapeHeatmap, GlyphInk::Off, None);
    assert!(!off.iter().any(|prim| matches!(prim, ScenePrim::Rect(..))));
    assert!(
        off.iter()
            .any(|prim| matches!(prim, ScenePrim::RectStroke(..))),
        "the block's outline stays"
    );
}

/// The bubbles glyph's largest dot is the size: it grows along the scale's range.
#[test]
fn the_largest_bubble_grows_with_the_size() {
    let big = |size| match prims(LayerToggle::Bubbles, GlyphInk::Lit, size)[0] {
        ScenePrim::Circle(_, radius, _) => radius,
        _ => panic!("the largest dot comes first"),
    };
    assert_eq!(big(None), BIG_DOT);
    assert_eq!([big(Some(0.0)), big(Some(1.0))], BIG_DOT_RANGE);
    assert!(big(Some(0.2)) < big(Some(0.6)));
}
