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
        preset: false,
        alarm: false,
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
