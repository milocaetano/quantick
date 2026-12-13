use super::*;
use crate::{LIGHT, ResolvedTheme, contrast::contrast_ratio};

/// The mark spans both legs, never leaves the triangle, and never crosses
/// the sheet's rounded corner.
#[test]
fn the_corner_mark_fills_the_triangle_inside_the_rounded_corner() {
    let radius = TAB_CORNER_PT;
    let points = corner_mark(radius);
    assert_eq!(points.first(), Some(&[0.0, WORKSPACE_CORNER_PT]));
    assert_eq!(points.last(), Some(&[WORKSPACE_CORNER_PT, 0.0]));
    for &[x, y] in &points {
        assert!(x >= 0.0 && y >= 0.0 && x + y <= WORKSPACE_CORNER_PT + 1e-4);
        if x < radius && y < radius {
            let off = ((x - radius).powi(2) + (y - radius).powi(2)).sqrt();
            assert!((off - radius).abs() < 1e-4, "{x},{y} leaves the corner");
        }
    }
    assert_eq!(corner_mark(0.0)[1], [0.0, 0.0]);
}

#[test]
fn each_feed_state_has_its_own_shape_or_colour() {
    let all = [
        FeedMark::Live,
        FeedMark::Attention,
        FeedMark::Replay,
        FeedMark::Lost,
        FeedMark::Stopped,
    ];
    // Attention is told from live and from lost by shape alone.
    for other in [FeedMark::Live, FeedMark::Lost] {
        assert_ne!(feed_shape(FeedMark::Attention), feed_shape(other));
    }
    for (index, a) in all.iter().enumerate() {
        for b in &all[index + 1..] {
            assert!(
                feed_shape(*a) != feed_shape(*b) || feed_token(*a) != feed_token(*b),
                "{a:?} {b:?}"
            );
            assert_ne!(feed_token(*a), Token::Amber, "amber means unsaved");
        }
    }
}

#[test]
fn the_active_tab_wears_the_toolbar_sheet_and_the_rest_a_block() {
    assert_eq!(tab_fill(true), Token::ToolbarSheet);
    assert_eq!(tab_fill(false), Token::TabIdleFill);
    assert_eq!(tab_ink(true), Token::TextPrimary);
    assert_eq!(tab_ink(false), Token::TextMuted);
}

/// The three layout tokens differ between the themes. An idle tab's inks
/// (the strip's palette) stay readable on the strip and on its block, the
/// active tab's (the theme's own) on the toolbar sheet, in both themes.
#[test]
fn dark_and_light_resolve_distinct_readable_strip_tokens() {
    let dark = ResolvedTheme::default();
    let light = ResolvedTheme::parse(LIGHT).unwrap();
    for (token, want) in [
        (Token::TabStrip, [[0x10, 0x14, 0x1D], [0x25, 0x2F, 0x37]]),
        (Token::TabBand, [[0x3A, 0xF0, 0xB2], [0x12, 0xC6, 0x8C]]),
        (Token::TabIdleFill, [[0x1B, 0x20, 0x2D], [0xCF, 0xCC, 0xC7]]),
        (
            Token::ToolbarSheet,
            [[0x17, 0x1B, 0x26], [0xED, 0xED, 0xED]],
        ),
    ] {
        for (theme, rgb) in [(&dark, want[0]), (&light, want[1])] {
            let palette = [theme, theme.title_strip()][usize::from(token == Token::TabStrip)];
            assert_eq!(palette.color(token).to_array()[..3], rgb, "{}", token.key());
        }
    }
    let outline = |theme: &ResolvedTheme| theme.color(Token::TabIdleOutline).to_array();
    assert_eq!(outline(&dark), [0x42, 0x4B, 0x60, 255]);
    assert_eq!(outline(&light)[3], 0, "Light's idle tab has no edge");
    // Text at 4.5:1; the feed marks are graphics, 3:1. The wordmark is a
    // logotype, which has no contrast floor (WCAG 1.4.3, 1.4.11).
    let text = [(Token::TextMuted, 4.5), (Token::ReplayInk, 4.5)];
    let marks = [
        FeedMark::Live,
        FeedMark::Attention,
        FeedMark::Lost,
        FeedMark::Stopped,
    ];
    let graphics = marks.map(|mark| (feed_token(mark), 3.0));
    for theme in [&dark, &light] {
        // Market tabs wear the theme's inks on both their faces.
        for under in [tab_fill(false), tab_fill(true)].map(|fill| theme.color(fill)) {
            for (ink, floor) in text.into_iter().chain(graphics) {
                let ratio = contrast_ratio(theme.color(ink), under);
                assert!(ratio >= floor, "{} {}: {ratio}", theme.name, ink.key());
            }
        }
        // The strip's own inks (window buttons, menu) on the strip.
        let strip = theme.title_strip();
        let ratio = contrast_ratio(strip.color(Token::TextMuted), strip.color(Token::TabStrip));
        assert!(ratio >= 4.5, "{} strip: {ratio}", theme.name);
    }
}

#[test]
fn the_active_tab_is_a_band_under_the_sheet_and_an_idle_one_an_edged_block() {
    let active = tab_layers(true);
    assert_eq!(
        active.iter().map(|l| l.fill).collect::<Vec<_>>(),
        [Token::TabBand, Token::ToolbarSheet]
    );
    assert_eq!(active[1].inset, TAB_BAND_PT);
    assert!(active.iter().all(|layer| layer.outline.is_none()));
    assert_eq!(active[0].height, Some(TAB_CORNER_PT));
    assert_eq!(active[1].height, None);
    let idle = tab_layers(false);
    assert_eq!(idle.len(), 1);
    assert_eq!(idle[0].outline, Some(Token::TabIdleOutline));
    assert_eq!(idle[0].fill, Token::TabIdleFill);
}

#[test]
fn home_glows_in_full_when_shown_and_by_half_when_hovered() {
    assert_eq!(home_glow_strength(true, false), Some(1.0));
    assert_eq!(home_glow_strength(true, true), Some(1.0));
    assert_eq!(home_glow_strength(false, true), Some(HOME_GLOW_HOVER));
    assert_eq!(home_glow_strength(false, false), None);
}

#[test]
fn the_glow_mesh_is_a_closed_disc_brightest_at_its_centre() {
    let mesh = glow_mesh();
    assert_eq!(mesh.vertices[0], (HOME_GLOW_OFFSET_PT, 1.0));
    let radius = HOME_GLOW_DIAMETER_PT / 2.0;
    let [cx, cy] = HOME_GLOW_OFFSET_PT;
    for &([x, y], strength) in &mesh.vertices {
        assert!((x - cx).hypot(y - cy) <= radius + 1e-3);
        assert!((0.0..=1.0).contains(&strength));
    }
    assert_eq!(mesh.indices.len() % 3, 0);
    let count = mesh.vertices.len() as u32;
    assert!(mesh.indices.iter().all(|&index| index < count));
}

#[test]
fn the_home_glow_peaks_at_its_centre_and_fades_out_at_its_rim() {
    assert_eq!(glow_falloff(0.0), 1.0);
    assert!(glow_falloff(1.0).abs() < f32::EPSILON);
    assert_eq!(glow_falloff(1.5), 0.0);
    assert_eq!(glow_falloff(-0.1), 0.0);
    let samples: Vec<f32> = (0..10)
        .map(|step| glow_falloff(step as f32 / 10.0))
        .collect();
    assert!(
        samples.windows(2).all(|pair| pair[0] > pair[1]),
        "{samples:?}"
    );
}

#[test]
fn the_change_is_green_or_red_on_the_open_tab_only() {
    use std::cmp::Ordering::{Equal, Greater, Less};
    assert_eq!(change_token(Greater, true, true), Token::TabChangeUp);
    assert_eq!(change_token(Less, true, true), Token::TabChangeDown);
    assert_eq!(change_token(Equal, true, true), tab_ink(true));
    for sign in [Greater, Less, Equal] {
        assert_eq!(change_token(sign, false, false), tab_ink(false));
        assert_eq!(change_token(sign, false, true), tab_ink(true));
    }
}

/// The open tab's change wears the mock's green and red in both themes,
/// not the ladder's inks (Light's sell ink is near-black); a stored copy
/// frozen before the keys existed takes its own mode's pair.
#[test]
fn the_open_tabs_change_wears_the_mocks_gain_and_loss_inks() {
    let mocks = [
        ([0x3A, 0xF0, 0xB2], [0xFF, 0x6B, 0x78]),
        ([0x0B, 0x8A, 0x5C], [0xC6, 0x2F, 0x3A]),
    ];
    let frozen = |source: &str| {
        let lines = source
            .lines()
            .filter(|line| !line.starts_with("tab_change_"));
        ResolvedTheme::parse(&lines.collect::<Vec<_>>().join("\n")).unwrap()
    };
    for (source, (up, down)) in [crate::DARK, LIGHT].into_iter().zip(mocks) {
        for theme in [ResolvedTheme::parse(source).unwrap(), frozen(source)] {
            let ink = |token| theme.title_strip().color(token).to_array()[..3].to_vec();
            assert_eq!(ink(Token::TabChangeUp), up, "{}", theme.name);
            assert_eq!(ink(Token::TabChangeDown), down, "{}", theme.name);
        }
    }
}

#[test]
fn a_closed_icon_is_grey_of_its_own_lightness_and_its_glyph_reads() {
    assert_eq!(icon_grey([0xF7, 0x93, 0x1A]), [160, 160, 160]);
    assert_eq!(icon_grey([0, 0, 0]), [0, 0, 0]);
    assert_eq!(icon_grey([255, 255, 255]), [255, 255, 255]);
    assert_eq!(icon_glyph_ink([0x3B, 0x42, 0x50]), [255, 255, 255]);
    assert_eq!(icon_glyph_ink([0xF7, 0x93, 0x1A]), [255, 255, 255]);
    assert_eq!(icon_glyph_ink([200, 200, 200]), ICON_GLYPH_DARK);
    let orange = Some([0xF7, 0x93, 0x1A]);
    assert_eq!(icon_inks(orange, true), (orange, [0xFF; 3]));
    assert_eq!(icon_inks(orange, false).0, Some([160, 160, 160]));
    assert_eq!(icon_inks(None, true), (None, [0xFF; 3]));
}
