use super::*;
use crate::config::theme::{OrderflowRenderStyle, PaletteChoice, heat_fill_parts};
use quantick_appearance::color::PremultipliedRgba;
use quantick_appearance::contrast::{oklab, oklab_distance};
use quantick_appearance::{ChartSurface, LIGHT, ResolvedTheme};
use quantick_orderbook::BookSide;

#[test]
fn each_colours_name_its_own_profile_and_a_defined_one_has_none() {
    for colours in HeatColours::ALL.iter().copied() {
        assert_eq!(HeatColours::of(colours.profile()), Some(colours));
    }
    let mut defined = HeatColours::Bluish.profile();
    defined.rank_rows = false;
    assert_eq!(HeatColours::of(defined), None);
}

/// The sixteen bands a look paints on `canvas`, weakest first, as they read
/// over it.
fn bands(style: &OrderflowRenderStyle, canvas: PremultipliedRgba) -> Vec<PremultipliedRgba> {
    let opacity = HeatmapConfig::default().opacity;
    (1..=16_u8)
        .map(|band| {
            let intensity = f32::from(band) / 16.0;
            let (rgb, alpha) =
                heat_fill_parts(style, BookSide::Bid, intensity, intensity * opacity).unwrap();
            let [r, g, b, _] = canvas.to_array();
            let over = |ink: u8, ground: u8| {
                (f32::from(ink) * alpha + f32::from(ground) * (1.0 - alpha)).round() as u8
            };
            PremultipliedRgba::from_rgb(over(rgb[0], r), over(rgb[1], g), over(rgb[2], b))
        })
        .collect()
}

/// On the dark pane, the light theme's slate and the lit white one: a resting
/// level never blends into the ground, and the walls (the top two bands)
/// stand far from the ground and from every ordinary band.
#[test]
fn both_colours_read_on_every_ground_with_their_walls_apart() {
    let dark = ResolvedTheme::bundled_dark();
    let light = ResolvedTheme::parse(LIGHT).unwrap();
    let grounds = [
        ("dark", dark.surface(ChartSurface::Flow)),
        ("light", light.surface(ChartSurface::Flow)),
        ("lit", light.surface(ChartSurface::LitFlow)),
    ];
    for (ground, theme) in grounds {
        let canvas = theme.color(quantick_appearance::Token::Canvas);
        for colours in HeatColours::ALL.iter().copied() {
            let config = HeatmapConfig {
                heat_profile: colours.profile(),
                palette: PaletteChoice::Inherited,
                ..HeatmapConfig::default()
            };
            let style =
                OrderflowRenderStyle::with_appearance(&config, canvas.to_array(), &theme.orderflow);
            let bands = bands(&style, canvas);
            let name = format!("{ground} {}", colours.label());
            for (index, band) in bands.iter().enumerate() {
                let apart = oklab_distance(*band, canvas);
                assert!(apart >= 0.02, "{name}: band {} at {apart}", index + 1);
            }
            for wall in &bands[14..] {
                let apart = oklab_distance(*wall, canvas);
                assert!(apart >= 0.4, "{name}: a wall at {apart} from the ground");
                for ordinary in &bands[..9] {
                    let apart = oklab_distance(*wall, *ordinary);
                    assert!(apart >= 0.15, "{name}: a wall at {apart} from the book");
                }
            }
        }
    }
}

/// On white, a larger level of the bluish look is never lighter.
#[test]
fn bluish_only_darkens_with_size_on_white() {
    let lit = ResolvedTheme::parse(LIGHT).unwrap();
    let lit = lit.surface(ChartSurface::LitFlow);
    let style =
        OrderflowRenderStyle::with_appearance(&HeatmapConfig::default(), [255; 4], &lit.orderflow);
    let white = PremultipliedRgba::from_rgb(255, 255, 255);
    let lightness: Vec<f32> = (bands(&style, white).into_iter())
        .map(|band| oklab(band)[0])
        .collect();
    assert!(
        lightness.windows(2).all(|pair| pair[1] <= pair[0]),
        "{lightness:?}"
    );
}

/// Each reset restores what its own panel sets: the L2 one the colours, not
/// the bubble look's palette; the bubble one never the heat's model.
#[test]
fn each_reset_leaves_the_other_panels_choice() {
    let mut l2 = HeatmapConfig {
        heat_colours: Some(HeatColours::Colourful),
        palette: PaletteChoice::legacy(),
        ..HeatmapConfig::default()
    };
    l2.reset_l2_visuals();
    assert_eq!(l2.heat_colours, None);
    assert_eq!(l2.palette, PaletteChoice::legacy());

    let mut bubbles = HeatmapConfig::default();
    bubbles.set_heat_model(HeatModel::Smoothed);
    bubbles.reset_bubble_visuals();
    assert_eq!(bubbles.heat_model(), HeatModel::Smoothed);
}

/// A colour switch regroups no dot and folds the tape into the same cells;
/// the averaged model, which moves the lane's clock, does regroup.
#[test]
fn a_colour_switch_keeps_the_tapes_groups() {
    let before = HeatmapConfig::default();
    let mut after = before.clone();
    after.heat_colours = Some(HeatColours::Colourful);
    after.heat_profile = HeatColours::Colourful.profile();
    assert!(after.same_tape_grouping(&before));
    assert_eq!(after.tape_fold(), before.tape_fold());
    assert!(!after.same_tape_settings(&before), "the book reads again");
    after.set_heat_model(HeatModel::Smoothed);
    assert!(!after.same_tape_grouping(&before));
}
