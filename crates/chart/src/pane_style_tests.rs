use super::*;
#[test]
fn independent_panes_inherit_theme_and_keep_authored_fields() {
    let legacy = ChartStyle::default();
    let light = ResolvedTheme::parse(quantick_appearance::LIGHT).unwrap();
    let dark = ResolvedTheme::default();
    let mut panes = [PaneStyle::default(); 4];
    let mut edited = panes[1].resolve(&legacy, &light);
    edited.candles.bull_fill = [1, 2, 3];
    edited.ownership.bull_fill = quantick_appearance::Inheritance::Explicit;
    edited.candles.wick_width = 3.0;
    panes[1].set(edited);
    for theme in [&dark, &light] {
        assert_eq!(
            panes[1].resolve(&legacy, theme).candles.bull_fill,
            [1, 2, 3]
        );
        assert_eq!(panes[1].resolve(&legacy, theme).candles.wick_width, 3.0);
        for index in [0, 2, 3] {
            assert_eq!(panes[index].authored(), None);
        }
    }
    assert_ne!(
        panes[1].resolve(&legacy, &dark).candles.bear_fill,
        panes[1].resolve(&legacy, &light).candles.bear_fill
    );
}
#[test]
fn a_pane_s_canvas_is_the_background_it_paints_explicit_or_themed() {
    use quantick_appearance::Ground;
    let light = ResolvedTheme::parse(quantick_appearance::LIGHT).unwrap();
    let legacy = ChartStyle::default();
    let themed = PaneStyle::default();
    let ground = |pane: &PaneStyle, surface| {
        light
            .drawing_palette(pane.canvas(&legacy, &light, surface))
            .1
    };
    assert_eq!(ground(&themed, ChartSurface::Paper), Ground::Light);
    assert_eq!(ground(&themed, ChartSurface::Flow), Ground::Dark);
    let mut dark = themed.resolve(&legacy, &light);
    dark.canvas.background = [16, 18, 24];
    dark.ownership.background = Inheritance::Explicit;
    let made_dark = PaneStyle::new(Some(dark));
    assert_eq!(ground(&made_dark, ChartSurface::Paper), Ground::Dark);
    let mut none = dark;
    none.canvas.background_enabled = false;
    let unpainted = PaneStyle::new(Some(none));
    assert_eq!(
        unpainted
            .canvas(&legacy, &light, ChartSurface::Paper)
            .background,
        None
    );
    assert_eq!(ground(&unpainted, ChartSurface::Paper), Ground::Light);
}
#[test]
fn the_light_time_grid_reads_as_it_paints_whatever_the_seed_holds() {
    let light = ResolvedTheme::parse(quantick_appearance::LIGHT).unwrap();
    // A fresh seed, never resolved; and one saved before the switch
    // existed, which owns an off grid.
    let fresh = ChartStyle::default();
    let mut saved = ChartStyle::default();
    saved.ownership.time_grid = Inheritance::Explicit;
    let mut handed_back = saved;
    handed_back.ownership.time_grid = Inheritance::Theme;
    for (legacy, authored) in [
        (fresh, None),
        (fresh, Some(fresh)),
        (saved, None),
        (saved, Some(handed_back)),
    ] {
        let mut pane = PaneStyle::new(authored);
        pane.follow_theme(&light, ChartSurface::Paper);
        let painted = pane.resolve(&legacy, &light).canvas.time_grid_enabled;
        assert_eq!(pane.time_grid(&legacy), painted, "{authored:?}");
        pane.set_time_grid(&legacy, !painted);
        assert_eq!(pane.time_grid(&legacy), !painted);
        assert_eq!(
            pane.resolve(&legacy, &light).canvas.time_grid_enabled,
            !painted
        );
    }
    let mut pane = PaneStyle::default();
    pane.follow_theme(&light, ChartSurface::Flow);
    assert!(pane.time_grid(&fresh), "Light's Bookmap surface keeps it");
    pane.follow_theme(&ResolvedTheme::default(), ChartSurface::Paper);
    assert!(!pane.time_grid(&fresh), "Dark opens without it");
}
#[test]
fn focus_and_stale_identity_never_replace_pinned_target() {
    let first = StyleTarget {
        tab_id: 1,
        pane_id: 2,
    };
    let other = StyleTarget {
        tab_id: 3,
        pane_id: 4,
    };
    let mut editor = StyleEditor::default();
    editor.pin(first);
    assert_eq!(editor.resolve(None, other), first);
    assert_eq!(editor.resolve(Some(other), first), other);
}
