use super::*;

#[test]
fn a_hint_cannot_cover_the_swap_badge_of_a_short_lower_pane() {
    let area = CanvasRect::new(0.0, 0.0, 1000.0, 340.0);
    let mut state = CanvasState::from_preset(canvas::preset("time").unwrap());
    let slot = state.add(canvas::PaneKind::Time, area).unwrap();
    state
        .dock(
            slot,
            DockTarget::Beside {
                slot: 0,
                side: Edge::Bottom,
            },
        )
        .unwrap();
    let added = state.add(canvas::PaneKind::Time, area).unwrap();
    let visible = guides(&state, area, added, CanvasPoint::new(500.0, 255.0));
    assert!(
        visible
            .iter()
            .any(|guide| matches!(guide.mark, GuideMark::Swap) && guide.selected)
    );
    assert!(!hint_fits(
        area,
        CanvasRect::new(350.0, 248.0, 300.0, 24.0),
        &visible
    ));
    assert!(hint_fits(
        area,
        CanvasRect::new(350.0, 111.0, 300.0, 24.0),
        &visible
    ));
}
