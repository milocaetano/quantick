//! Scalar bubble dressing shared by painters and headless style consumers.

use super::{BubbleStyle, INV_PHI, theme::finite_unit};

pub mod flow;
mod perimeter;
pub use perimeter::inner_perimeter_quads;
mod sector;
pub use sector::SectorGeometry;

/// Interior alpha of a hollow bubble, as a fraction of the configured fill
/// alpha: enough tint to keep the area readable, light enough that the ring
/// is what the eye catches.
pub const HOLLOW_FILL_ALPHA: f32 = 0.22;

/// Ring thickness of a hollow bubble as a fraction of its radius, and the
/// pixel range it is held to.
const HOLLOW_RING_SCALE: f32 = 0.42;
const HOLLOW_MIN_RING_PX: f32 = 1.2;
const HOLLOW_MAX_RING_PX: f32 = 3.0;

pub fn hollow_ring_width(radius: f32) -> f32 {
    (radius * HOLLOW_RING_SCALE).clamp(HOLLOW_MIN_RING_PX, HOLLOW_MAX_RING_PX)
}

/// Width of the dark separator hair drawn just outside a bubble's rim, as a
/// fraction of the radius, and the pixel range it is held to. It keeps buy
/// bubbles apart from the heat ramp's matching greens; proportional so every
/// bubble is the same drawing at a different size.
const SEPARATOR_RING_SCALE: f32 = 0.14;
const SEPARATOR_MIN_RING_PX: f32 = 0.5;
const SEPARATOR_MAX_RING_PX: f32 = 1.5;

/// Alpha of that hair: translucent black, so it darkens whatever heat is
/// behind it instead of assuming one canvas colour.
pub const SEPARATOR_RING_ALPHA: u8 = 170;

pub fn separator_ring_width(radius: f32) -> f32 {
    (radius * SEPARATOR_RING_SCALE).clamp(SEPARATOR_MIN_RING_PX, SEPARATOR_MAX_RING_PX)
}

/// The white halo a rimmed (lit) bubble wears outside its rim, as a share of
/// its radius, and the pixel range it is held to.
const LIT_HALO_SCALE: f32 = 0.25;
const LIT_HALO_MIN_PX: f32 = 1.5;
const LIT_HALO_MAX_PX: f32 = 3.5;

pub fn lit_halo_width(radius: f32) -> f32 {
    (radius * LIT_HALO_SCALE).clamp(LIT_HALO_MIN_PX, LIT_HALO_MAX_PX)
}

/// The darker rim a rimmed (lit) bubble wears at its edge, whatever the
/// look's outline width: flat bubbles on white have no shading to edge them.
pub const FLAT_RIM_PX: f32 = 1.25;

/// Pixels added beyond `front_length_scale × radius`, so the consumption mark
/// on even the smallest bubble is long enough to read as a mark.
pub const FRONT_END_PADDING_PX: f32 = 6.0;

/// How far the halo opens up at full print size, as a fraction of
/// `halo_strength`.
const HALO_SIZE_BOOST: f32 = 0.5;

/// Rim alpha relative to the fill; a hair below opaque so the rim reads as the
/// bubble's edge, not a separate ring.
pub const RIM_ALPHA: f32 = 0.96;

/// Impact-ring alpha every consuming print gets, before the matched share.
pub const IMPACT_RING_BASE_ALPHA: f32 = 0.75;

/// Share of the impact ring's alpha that tracks how much of the print actually
/// matched resting liquidity, so a full sweep rings brighter than a nibble.
const IMPACT_RING_MATCH_ALPHA: f32 = 0.25;

/// Matched-fraction floor for the consumption marks: a barely matched print
/// still ate something, so it still leaves a visible mark.
const MIN_MATCH_STRENGTH: f32 = 0.25;

/// Fraction of the radius the sphere's lit core is offset toward the upper
/// left. One fixed light direction, so the gradient reads as volume, not data.
pub const SPHERE_LIGHT_OFFSET: f32 = 0.35;

/// Radius of the sphere's full-brightness core ring, as a fraction of the
/// bubble radius: highlight → side colour inside it, side colour → darkened
/// rim outside it.
pub const SPHERE_CORE_RADIUS: f32 = 0.62;

/// Ring segments per pixel of radius on a sphere-shaded bubble, bounded by
/// [`SPHERE_MIN_SEGMENTS`] and [`SPHERE_MAX_SEGMENTS`].
const SPHERE_SEGMENTS_PER_RADIUS_PX: f32 = 2.0;
const SPHERE_MIN_SEGMENTS: usize = 12;
const SPHERE_MAX_SEGMENTS: usize = 32;

pub fn sphere_segments(radius: f32) -> usize {
    ((radius * SPHERE_SEGMENTS_PER_RADIUS_PX) as usize)
        .clamp(SPHERE_MIN_SEGMENTS, SPHERE_MAX_SEGMENTS)
}

/// Half-length, in pixels, of the vertical consumption front on a bubble of
/// this radius.
pub fn front_half_length(radius: f32, bubbles: &BubbleStyle) -> f32 {
    radius * bubbles.front_length_scale + FRONT_END_PADDING_PX
}

/// Halo alpha for a print of this normalized size.
pub fn halo_alpha(size: f32, bubbles: &BubbleStyle) -> f32 {
    (bubbles.halo_strength * (1.0 + HALO_SIZE_BOOST * finite_unit(size))).min(1.0)
}

/// Impact-ring alpha for a print that matched this fraction of resting
/// liquidity.
pub fn impact_ring_alpha(matched_fraction: f32) -> f32 {
    IMPACT_RING_BASE_ALPHA
        + finite_unit(matched_fraction).max(MIN_MATCH_STRENGTH) * IMPACT_RING_MATCH_ALPHA
}

/// Half-height of the trail behind a bubble of this radius: `1/φ` of the
/// radius, so the trail stays strictly smaller than its bubble, held to a
/// pixel range.
pub fn trail_half_height(radius: f32) -> f32 {
    (radius * INV_PHI).clamp(TRAIL_MIN_HALF_HEIGHT_PX, TRAIL_MAX_HALF_HEIGHT_PX)
}

const TRAIL_MIN_HALF_HEIGHT_PX: f32 = 1.5;
const TRAIL_MAX_HALF_HEIGHT_PX: f32 = 9.0;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bubble_marks_scale_with_size_and_matched_share() {
        let bubbles = BubbleStyle::default();
        // The front grows with the radius, and never collapses to nothing on
        // the smallest bubble.
        assert!(front_half_length(10.0, &bubbles) > front_half_length(2.0, &bubbles));
        assert!(front_half_length(0.0, &bubbles) >= FRONT_END_PADDING_PX);
        // A sweep haloes brighter than a routine print, and alpha stays legal.
        assert!(halo_alpha(1.0, &bubbles) > halo_alpha(0.0, &bubbles));
        assert!(halo_alpha(1.0, &bubbles) <= 1.0);
        assert_eq!(
            halo_alpha(0.0, &bubbles),
            bubbles.halo_strength,
            "an unsized print gets the plain halo"
        );
        assert!(
            halo_alpha(f32::NAN, &bubbles).is_finite(),
            "a non-finite size must not poison the alpha"
        );
        // The ring brightens with the share of the print that matched, from a
        // floor that keeps a nibble visible.
        assert!(impact_ring_alpha(1.0) > impact_ring_alpha(0.0));
        assert!(impact_ring_alpha(0.0) >= IMPACT_RING_BASE_ALPHA);
        assert!(impact_ring_alpha(1.0) <= 1.0);
    }
}

#[cfg(test)]
mod lit_halo_tests {
    use super::*;

    #[test]
    fn a_lit_halo_is_about_three_pixels_on_an_ordinary_bubble_and_bounded() {
        assert_eq!(lit_halo_width(12.0), 3.0);
        assert_eq!(lit_halo_width(2.0), 1.5);
        assert_eq!(lit_halo_width(40.0), 3.5);
        assert!(lit_halo_width(12.0) > separator_ring_width(12.0));
    }
}
