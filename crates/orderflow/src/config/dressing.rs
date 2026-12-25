//! Scalar bubble dressing shared by painters and headless style consumers.

use super::{BubbleStyle, theme::finite_unit};

pub mod flow;
mod perimeter;
pub use perimeter::inner_perimeter_quads;
mod sector;
pub use sector::SectorGeometry;

/// Interior alpha of an oversized opening region, as a fraction of its fill
/// alpha: enough tint to keep the area readable.
pub const HOLLOW_FILL_ALPHA: f32 = 0.22;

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

/// How far the halo opens up at full print size, as a fraction of
/// `halo_strength`.
const HALO_SIZE_BOOST: f32 = 0.5;

/// Rim alpha relative to the fill; a hair below opaque so the rim reads as the
/// bubble's edge, not a separate ring.
pub const RIM_ALPHA: f32 = 0.96;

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

/// Halo alpha for a print of this normalized size.
pub fn halo_alpha(size: f32, bubbles: &BubbleStyle) -> f32 {
    (bubbles.halo_strength * (1.0 + HALO_SIZE_BOOST * finite_unit(size))).min(1.0)
}

#[cfg(test)]
#[path = "dressing_inline_tests.rs"]
mod dressing_inline_tests;

#[cfg(test)]
#[path = "lit_halo_tests.rs"]
mod lit_halo_tests;
