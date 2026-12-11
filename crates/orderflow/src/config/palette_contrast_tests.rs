//! The bundled dark heat palette read the way a trader reads it: each band
//! composited at the default look over the two dark grounds the heat paints
//! on, measured in CIELAB (CIE76). Adjacent bands and size ratios must stay
//! visibly apart.
//!
//! Sizes reach the ramp through the auto-ranged log scale,
//! `t = (4 log2 d - floor_q) / span_q`, floored at the presence band; it is
//! spelled out here (`intensity_of`) until the projection owns it, so these
//! tests pin the intensity-to-colour stage alone.
use super::*;
use crate::config::HeatmapConfig;
use crate::config::theme::{heat_fill_parts, quantize_heat};
use quantick_appearance::ResolvedTheme;

/// The heat's bands; [`sixteen_bands_and_the_lowest_is_painted`] pins it.
const BANDS: f32 = 16.0;
/// The chart's dark canvas and the slate flow island.
const CANVASES: [[u8; 3]; 2] = [[0x13, 0x17, 0x22], [0x25, 0x2F, 0x37]];
const SIDES: [BookSide; 2] = [BookSide::Bid, BookSide::Ask];

fn dark_style() -> OrderflowRenderStyle {
    let mut style = OrderflowRenderStyle::default();
    let dark = ResolvedTheme::bundled_dark();
    style.resolve_palette(PaletteChoice::Inherited, &dark.orderflow);
    style
}

/// sRGB to CIELAB under D65.
fn lab(rgb: [f64; 3]) -> [f64; 3] {
    let linear = |c: f64| {
        let c = c / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let [r, g, b] = rgb.map(linear);
    let x = (0.4124 * r + 0.3576 * g + 0.1805 * b) / 0.95047;
    let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let z = (0.0193 * r + 0.1192 * g + 0.9505 * b) / 1.08883;
    let f = |t: f64| {
        if t > 216.0 / 24389.0 {
            t.cbrt()
        } else {
            (24389.0 / 27.0 * t + 16.0) / 116.0
        }
    };
    let (fx, fy, fz) = (f(x), f(y), f(z));
    [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
}

/// CIE76: Euclidean distance in CIELAB.
fn delta_e(a: [f64; 3], b: [f64; 3]) -> f64 {
    let (a, b) = (lab(a), lab(b));
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

fn ground(canvas: [u8; 3]) -> [f64; 3] {
    canvas.map(f64::from)
}

/// What one uncarried cell of `intensity` leaves on `canvas` at the default
/// look: its colour source-over at the alpha the projection hands the paint.
fn painted(
    style: &OrderflowRenderStyle,
    side: BookSide,
    intensity: f32,
    canvas: [u8; 3],
) -> [f64; 3] {
    let base_alpha = intensity * HeatmapConfig::default().opacity;
    let (rgb, alpha) = heat_fill_parts(style, side, intensity, base_alpha)
        .unwrap_or_else(|| panic!("intensity {intensity} paints"));
    let alpha = f64::from(alpha);
    std::array::from_fn(|i| f64::from(rgb[i]) * alpha + f64::from(canvas[i]) * (1.0 - alpha))
}

/// A heat scale of anchors in quarter octaves: the size at `floor_q` sits at
/// the ramp's foot, the one at `floor_q + span_q` at its top.
#[derive(Clone, Copy, Debug)]
struct Scale {
    floor_q: i32,
    span_q: i32,
}

impl Scale {
    fn floor(self) -> f64 {
        (f64::from(self.floor_q) / 4.0).exp2()
    }
    fn full(self) -> f64 {
        (f64::from(self.floor_q + self.span_q) / 4.0).exp2()
    }
    fn intensity_of(self, size: f64) -> f32 {
        let t = (4.0 * size.log2() - f64::from(self.floor_q)) / f64::from(self.span_q);
        (t.clamp(0.0, 1.0) as f32).max(1.0 / BANDS)
    }
}

#[test]
fn sixteen_bands_and_the_lowest_is_painted() {
    for k in 0..=16 {
        let band = k as f32 / BANDS;
        assert_eq!(quantize_heat(band), band);
    }
    assert_eq!(quantize_heat(0.5 / BANDS + 1e-4), 1.0 / BANDS);
    assert_eq!(quantize_heat(0.5 / BANDS - 1e-4), 0.0);
    let style = dark_style();
    for side in SIDES {
        for k in 1..=16 {
            assert!(heat_fill_parts(&style, side, k as f32 / BANDS, 0.5).is_some());
        }
    }
}

/// Every band reads apart from the next on both dark grounds, and the lowest
/// band reads apart from the ground itself.
#[test]
fn adjacent_dark_heat_bands_read_apart_on_both_grounds() {
    let style = dark_style();
    for canvas in CANVASES {
        for side in SIDES {
            let lowest = painted(&style, side, 1.0 / BANDS, canvas);
            let to_ground = delta_e(lowest, ground(canvas));
            assert!(to_ground >= 10.0, "{side:?} on {canvas:?}: {to_ground}");
            for k in 1..16 {
                let low = painted(&style, side, k as f32 / BANDS, canvas);
                let high = painted(&style, side, (k + 1) as f32 / BANDS, canvas);
                let apart = delta_e(low, high);
                assert!(
                    apart >= 10.0,
                    "{side:?} on {canvas:?}, bands {k}/{}: {apart}",
                    k + 1
                );
            }
        }
    }
}

/// On the widest scale (eight octaves) and the narrowest (two), sizes 2x apart
/// read at least 20 apart, 5x at least 30, 20x at least 40, wherever both sit
/// inside the scale.
#[test]
fn size_ratios_are_visibly_distinct() {
    let style = dark_style();
    let scales = [
        Scale {
            floor_q: 8,
            span_q: 32,
        },
        Scale {
            floor_q: 32,
            span_q: 8,
        },
    ];
    for scale in scales {
        for (ratio, at_least) in [(2.0, 20.0), (5.0, 30.0), (20.0, 40.0)] {
            let mut pairs = 0;
            for step in 0..=400 {
                let size =
                    scale.floor() * (scale.full() / scale.floor()).powf(f64::from(step) / 400.0);
                if size * ratio > scale.full() * (1.0 + 1e-9) {
                    break;
                }
                for canvas in CANVASES {
                    for side in SIDES {
                        let small = painted(&style, side, scale.intensity_of(size), canvas);
                        let large = painted(&style, side, scale.intensity_of(size * ratio), canvas);
                        let apart = delta_e(small, large);
                        assert!(
                            apart >= at_least,
                            "{scale:?} {side:?} on {canvas:?}: {size} against {ratio}x: {apart}"
                        );
                    }
                }
                pairs += 1;
            }
            // The narrowest scale spans only 4x: 5x and 20x pairs cannot sit in it.
            let fits = scale.full() / scale.floor() >= ratio;
            assert_eq!(pairs > 0, fits, "{scale:?} {ratio}x");
        }
    }
}
