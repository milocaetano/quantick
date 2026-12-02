//! Which cells the selected drawing's context bar shows, decided from what
//! the object can be asked for. Painting, sizes and input stay with the host.

use smallvec::SmallVec;

/// One cell of the bar, in paint order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    Grip,
    /// Present only for an object an operator other than the trader placed.
    Author,
    /// Arm the tool that drew this object again.
    DrawAgain,
    Color,
    Width,
    /// A position's target zone colour and opacity, ending in its default.
    TargetColor,
    /// A position's stop zone colour and opacity, ending in its default.
    StopColor,
    /// A position's risk/reward, named risk first.
    RiskReward,
    /// Type/glyph size, for the tools drawn as glyphs rather than strokes.
    GlyphSize,
    Separator,
    Duplicate,
    Lock,
    /// This object's own OHLC magnet, for the tools the magnet moves.
    Magnet,
    Hide,
    Sharing,
    Settings,
    Delete,
}

/// What the selected object can actually be asked for. An unsupported
/// property is absent, never a grey button ([`crate::MarkTool`]). Sharing is
/// the exception: its slot stays, disabled with [`UNSHAREABLE_REASON`], so
/// the gear beside it never shifts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capabilities {
    pub stroke_width: bool,
    pub glyph_size: bool,
    pub authored: bool,
    /// Whether the gear earns its slot; not when the inspector is pinned.
    pub settings: bool,
    /// Whether the OHLC magnet moves this object's anchors.
    pub magnet: bool,
    /// A long or short position: zone colours and risk/reward replace the
    /// colour and width cells, and it has no gear.
    pub position: bool,
    /// Whether the bar offers to arm the tool again (a freehand stroke).
    pub draw_again: bool,
}

/// Why a drawing cannot show on other charts, wherever its sharing control
/// is disabled: an anchor names no market time.
pub const UNSHAREABLE_REASON: &str =
    "An anchor has no market time yet, so it cannot show on other charts";

/// The cells of a bar for an object with these capabilities.
///
/// A `SmallVec`: rebuilt every frame something is selected, and the bar never
/// holds more cells than fit inline.
#[must_use]
pub fn slots(caps: Capabilities) -> SmallVec<[Slot; 14]> {
    let mut slots = SmallVec::from_slice(&[Slot::Grip]);
    if caps.authored {
        slots.push(Slot::Author);
        slots.push(Slot::Separator);
    }
    if caps.draw_again {
        slots.push(Slot::DrawAgain);
        slots.push(Slot::Separator);
    }
    if caps.position {
        slots.extend([Slot::TargetColor, Slot::StopColor, Slot::RiskReward]);
    } else {
        slots.push(Slot::Color);
    }
    if caps.stroke_width && !caps.position {
        slots.push(Slot::Width);
    }
    if caps.glyph_size {
        slots.push(Slot::GlyphSize);
    }
    slots.push(Slot::Separator);
    slots.push(Slot::Duplicate);
    // A position is a plan to reshape, not a level: no lock, no magnet.
    if !caps.position {
        slots.push(Slot::Lock);
    }
    if caps.magnet && !caps.position {
        slots.push(Slot::Magnet);
    }
    slots.push(Slot::Hide);
    slots.push(Slot::Sharing);
    if caps.settings && !caps.position {
        slots.push(Slot::Settings);
    }
    // The separator widens the gap before the trash (4 px to 9 px), so a
    // near miss of the gear lands on nothing.
    slots.push(Slot::Separator);
    slots.push(Slot::Delete);
    slots
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caps(position: bool) -> Capabilities {
        Capabilities {
            stroke_width: true,
            glyph_size: false,
            authored: false,
            settings: true,
            magnet: true,
            position,
            draw_again: false,
        }
    }

    /// A position's bar is its two colours and its risk/reward, with no gear,
    /// lock or magnet: every setting it has lives on the bar, kept small.
    #[test]
    fn a_position_trades_colour_width_and_gear_for_its_own_three_cells() {
        let position = slots(caps(true));
        assert_eq!(
            &position[1..4],
            &[Slot::TargetColor, Slot::StopColor, Slot::RiskReward]
        );
        for gone in [
            Slot::Color,
            Slot::Width,
            Slot::Settings,
            Slot::Lock,
            Slot::Magnet,
        ] {
            assert!(!position.contains(&gone), "{gone:?}");
        }
        let other = slots(caps(false));
        assert!(other.contains(&Slot::Settings) && other.contains(&Slot::Color));
        assert!(other.contains(&Slot::Lock) && other.contains(&Slot::Magnet));
        assert!(!other.contains(&Slot::RiskReward));
    }

    const PLAIN: Capabilities = Capabilities {
        stroke_width: true,
        authored: false,
        glyph_size: false,
        settings: true,
        magnet: true,
        position: false,
        draw_again: false,
    };

    #[test]
    fn only_a_stroke_the_trader_keeps_drawing_offers_the_pencil_first() {
        assert!(!slots(PLAIN).contains(&Slot::DrawAgain));
        let cells = slots(Capabilities {
            draw_again: true,
            ..PLAIN
        });
        assert_eq!(&cells[..3], &[Slot::Grip, Slot::DrawAgain, Slot::Separator]);
    }

    #[test]
    fn an_unsupported_property_is_absent_not_disabled() {
        let glyph_tool = slots(Capabilities {
            stroke_width: false,
            authored: false,
            glyph_size: true,
            settings: true,
            magnet: true,
            position: false,
            draw_again: false,
        });
        assert!(!glyph_tool.contains(&Slot::Width));
        assert!(glyph_tool.contains(&Slot::GlyphSize));

        let stroke_tool = slots(PLAIN);
        assert!(stroke_tool.contains(&Slot::Width));
        assert!(!stroke_tool.contains(&Slot::GlyphSize));
    }

    #[test]
    fn a_pinned_inspector_takes_the_gear_off_the_bar() {
        // The destination is already on screen; a button that leads where
        // the eye already is would be the dead slot the contract forbids.
        let pinned = slots(Capabilities {
            settings: false,
            ..PLAIN
        });
        assert!(!pinned.contains(&Slot::Settings));
        assert!(
            pinned.contains(&Slot::Delete),
            "everything else survives the gear leaving"
        );
    }

    #[test]
    fn the_trash_is_isolated_by_a_hairline() {
        let cells = slots(PLAIN);
        let trash = cells.iter().position(|slot| *slot == Slot::Delete).unwrap();
        assert_eq!(
            cells[trash - 1],
            Slot::Separator,
            "a hand that misses the neighbouring button must land on nothing"
        );
    }
}
