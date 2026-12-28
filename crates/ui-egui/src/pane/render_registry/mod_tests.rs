//! An additive package: no edits to built-in identities, policy or dispatch.
use super::*;
use crate::{pane::ChartPane, style::ChartStyle};
use quantick_engine::bar_registry::definitions::TICK;
use quantick_layers::LayerActions;
use quantick_layers::{
    LayerDescriptor, LayerScope, LayerSource, LayerState, Persistence, Requirement,
};
use quantick_session::pane_stack::TabPane;

static PROBE: LayerDescriptor = LayerDescriptor {
    id: "test_probe",
    label: "Probe",
    hint: "An independently registered layer.",
    source: LayerSource::Local,
    scope: LayerScope::Pane,
    persistence: Persistence::Layers,
    requirement: Requirement::None,
    on_tape: false,
    needs_tape: false,
    needs_depth: false,
    capture_gates_visibility: false,
    default_on: false,
    projection_demand: false,
};
const LAYER: ChartLayer = ChartLayer(&PROBE);
const PACKAGE: Package = Package {
    layers: &[LAYER],
    contributions: &[],
};
fn installed() -> ChartPane {
    let mut pane = ChartPane::flow(1, TICK.of(100), "TEST".to_owned());
    install(&mut pane);
    pane
}
pub(in crate::pane) fn install(pane: &mut ChartPane) {
    let packages: Vec<_> = PACKAGES.iter().copied().chain([PACKAGE]).collect();
    let registry = Box::leak(Box::new(RenderRegistry::new(&packages).unwrap()));
    pane.layers = LayerState::new(registry.layers());
    pane.layer_renderers = registry;
}
#[test]
fn new_package_reaches_production_discovery_operation_and_persistence() {
    let mut pane = installed();
    let style = ChartStyle::default();
    let catalog = pane.layers.registry();
    assert_eq!(
        catalog.layers().split_last(),
        Some((&LAYER, &ChartLayer::ALL[..])),
        "the built-in layers in menu order, then the new one"
    );
    let discovered = catalog.resolve("test_probe").unwrap();
    assert_eq!(discovered.label(), "Probe");
    assert!(!pane.layer_visible(discovered, &style));
    pane.set_layer_visible(discovered, true, &mut LayerActions::default());
    assert!(pane.layer_visible(discovered, &style));
    let text = quantick_layers::LayerDocument::encode(&pane.layer_read().states(&style)).unwrap();
    let restored = quantick_layers::LayerDocument::parse(&text)
        .unwrap()
        .resolve(pane.layers.registry());
    let mut second = installed();
    quantick_layers::apply_states(&mut second.layer_write(), &restored);
    assert!(second.layer_visible(discovered, &style));
    second.set_layer_visible(discovered, false, &mut LayerActions::default());
    assert!(!second.layer_visible(discovered, &style));
}
#[test]
fn registration_rejects_a_layer_listed_twice_without_painting() {
    const BUILT_IN: Package = Package {
        layers: &[ChartLayer::Grid],
        contributions: &[],
    };
    for (row, packages) in [
        ("one package twice", &[PACKAGE, PACKAGE][..]),
        ("a package listing a built-in layer", &[BUILT_IN][..]),
    ] {
        assert!(
            matches!(
                RenderRegistry::new(packages),
                Err(RegistrationError::DuplicateId)
            ),
            "{row}"
        );
    }
}
