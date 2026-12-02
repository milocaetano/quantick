//! Which cells the selected drawing's context bar shows, decided from what
//! the object can be asked for. Painting, sizes and input stay with the host.

use crate::Px;
use quantick_chart_interaction::tool_rail::BUTTON_HIT_PX;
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

/// Height of the bar: the rail's 32 px touch target with 4 px of air.
pub const BAR_HEIGHT_PX: f32 = 2.0 * BAR_PAD_Y_PX + BUTTON_HIT_PX;
/// The bar's horizontal padding.
pub const BAR_PAD_X_PX: f32 = 6.0;
/// The bar's vertical padding.
pub const BAR_PAD_Y_PX: f32 = 4.0;
/// Gap between two neighbouring slots.
pub const ITEM_GAP_PX: f32 = 4.0;
/// Width of the hairline that isolates a group.
pub const SEPARATOR_WIDTH_PX: f32 = 1.0;
/// Width of the drag grip.
pub const GRIP_WIDTH_PX: f32 = 18.0;
/// Room for the widest risk/reward button, `R/R 1:12.5`.
pub const RISK_REWARD_WIDTH_PX: f32 = 72.0;

/// Horizontal room a cell takes.
#[must_use]
pub fn slot_width(slot: Slot) -> f32 {
    match slot {
        Slot::Grip => GRIP_WIDTH_PX,
        Slot::Separator => SEPARATOR_WIDTH_PX,
        Slot::RiskReward => RISK_REWARD_WIDTH_PX,
        _ => BUTTON_HIT_PX,
    }
}

/// Size of a bar made of these cells.
#[must_use]
pub fn bar_size(slots: &[Slot]) -> Px {
    let content: f32 = slots.iter().map(|slot| slot_width(*slot)).sum();
    let gaps = ITEM_GAP_PX * (slots.len().saturating_sub(1)) as f32;
    Px::new(2.0f32.mul_add(BAR_PAD_X_PX, content + gaps), BAR_HEIGHT_PX)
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
}

#[cfg(test)]
#[path = "context_bar_tests.rs"]
mod context_bar_tests;
