//! The bundled dark heat palette read the way a trader reads it: each band
//! composited at the default look over the two dark grounds the heat paints
//! on, measured in CIELAB (CIE76). Adjacent bands and size ratios must stay
//! visibly apart.
//!
//! Sizes reach the ramp through the projection's own auto-ranged log scale,
//! [`HeatScale::intensity`]. The lit pane's palette is read on white.
use super::*;
use crate::config::HeatmapConfig;
use crate::config::theme::{HEAT_LEVELS as BANDS, heat_fill_parts, quantize_heat};
use crate::projection::HeatScale;
use quantick_appearance::{ChartSurface, LIGHT, ResolvedTheme};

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
/// inside the scale. A size within one band of the floor paints the presence
/// band, so doubling it on the widest scale climbs a single band: that pair
/// is held to the adjacent-band distance (10) instead.
#[test]
fn size_ratios_are_visibly_distinct() {
    let style = dark_style();
    let scales = [
        HeatScale {
            floor_q: 8,
            full_q: 40,
        },
        HeatScale {
            floor_q: 32,
            full_q: 40,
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
                        let small = painted(&style, side, scale.intensity(size, 1.0), canvas);
                        let large =
                            painted(&style, side, scale.intensity(size * ratio, 1.0), canvas);
                        let apart = delta_e(small, large);
                        let at_presence = scale.position(size) < f64::from(1.0 / BANDS);
                        let at_least = if at_presence { 10.0 } else { at_least };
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

/// On the lit pane every band paints, the lowest reads apart from the white
/// ground, and each band is at least as dark as the one below it.
#[test]
fn every_lit_band_paints_and_darkens_up_the_ramp() {
    let light = ResolvedTheme::parse(LIGHT).unwrap();
    let mut style = OrderflowRenderStyle::default();
    style.resolve_palette(
        PaletteChoice::Inherited,
        &light.surface(ChartSurface::LitFlow).orderflow,
    );
    let white = [0xFF; 3];
    for side in SIDES {
        let mut darkness = f64::NEG_INFINITY;
        for k in 1..=16 {
            let painted = painted(&style, side, k as f32 / BANDS, white);
            if k == 1 {
                let apart = delta_e(painted, ground(white));
                assert!(apart >= 8.0, "{side:?}: lowest band {apart} from white");
            }
            let dark = 100.0 - lab(painted)[0];
            assert!(
                dark >= darkness,
                "{side:?} band {k}: {dark} under {darkness}"
            );
            darkness = dark;
        }
    }
}
