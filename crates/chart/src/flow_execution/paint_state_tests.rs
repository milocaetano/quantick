use super::*;
use quantick_orderflow::projection::{
    PriceWindow,
    flow_tape::{FlowReference, FlowTapeView, project_flow_tape},
};
use quantick_orderflow::{TickBubbleStyle, TickReferenceMode};

fn source() -> Arc<FlowTapeFrame> {
    Arc::new(project_flow_tape(
        [],
        1,
        0,
        0,
        FlowTapeView {
            reference: FlowReference::Typed(1.into()),
            radius_limit: 32.0,
            ..FlowTapeView::window(
                0..1,
                PriceWindow::new(90.into(), 110.into()).unwrap(),
                200.0,
                100.0,
            )
        },
    ))
}

#[test]
fn display_readback_requires_the_same_source_and_look_and_clears_on_reset() {
    let source = source();
    let display = Arc::new(source.viewport_relative(5.0, |_| true));
    let tick = TickBubbleStyle {
        reference_mode: TickReferenceMode::VisibleMax,
        viewport_scale: Some(ViewportBubbleScale {
            x_units_per_pixel: 1.0 / 22.0,
            price_units_per_pixel: 1.0,
        }),
        ..TickBubbleStyle::fixed(1.0)
    };
    let look = Some((
        tick,
        quantick_orderflow::config::theme::PaletteChoice::default(),
    ));
    let mut state = FlowPaintState::default();
    assert!(state.frame_for(&source, look, 1.0).is_none());
    state.record(&source, Some(&display), look, 1.0);
    assert!(Arc::ptr_eq(
        &state.frame_for(&source, look, 1.0).unwrap(),
        &display
    ));
    let replaced = Arc::new((*source).clone());
    assert!(
        state.frame_for(&replaced, look, 1.0).is_none(),
        "identical revisions do not identify an allocation"
    );
    let changed = Some((
        TickBubbleStyle {
            zoom_regions: false,
            peak_spheres: None,
            max_radius: 48.0,
            ..tick
        },
        quantick_orderflow::config::theme::PaletteChoice::default(),
    ));
    assert!(state.frame_for(&source, changed, 1.0).is_none());
    let legacy = Some((
        TickBubbleStyle {
            zoom_regions: false,
            peak_spheres: None,
            viewport_scale: None,
            ..tick
        },
        quantick_orderflow::config::theme::PaletteChoice::default(),
    ));
    assert!(Arc::ptr_eq(
        &state.frame_for(&source, legacy, 1.0).unwrap(),
        &source
    ));
    state.clear();
    assert!(state.frame_for(&source, look, 1.0).is_none());
    state.record(&source, Some(&display), look, 1.0);
    state.record(&source, None, look, 1.0);
    assert!(state.frame_for(&source, look, 1.0).is_none());
}

#[test]
fn manual_legacy_scale_requires_matching_paint_without_changing_the_look() {
    let source = source();
    let display = Arc::new((*source).clone());
    let mut state = FlowPaintState::default();
    assert!(Arc::ptr_eq(
        &state.frame_for(&source, None, 1.0).unwrap(),
        &source
    ));
    assert!(state.frame_for(&source, None, 0.5).is_none());
    state.record(&source, Some(&display), None, 0.5);
    assert!(Arc::ptr_eq(
        &state.frame_for(&source, None, 0.5).unwrap(),
        &display
    ));
    assert!(state.frame_for(&source, None, 2.0).is_none());
    assert!(Arc::ptr_eq(
        &state.frame_for(&source, None, 1.0).unwrap(),
        &source
    ));
}
