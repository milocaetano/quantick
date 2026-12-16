//! The sphere picker's wording, painted from a view bound to its asset. The
//! look's rules are the pane core's tests.
use super::*;
use crate::panel_test_support::ShowInRoot as _;
use crate::panel_test_support::TestPass as _;
use quantick_stores::bubble_asset_store::{AssetBinding, AssetBubblesStore, SharedAssetBubbles};
use quantick_stores::bubble_presets::{BubblePresetFile, PresetSource, embedded};

fn from_document(document: BubblePresetFile) -> OrderflowView {
    let mut view = OrderflowView::new("TEST");
    // The construction stages, without sharing a process-global presets file.
    view.look = BubbleLook::open(
        (document, PresetSource::Embedded, None),
        &mut HeatmapConfig::default(),
    );
    let active = view.look.presets().active.clone();
    assert!(view.apply_preset(&active, false));
    view
}

/// A view on `market`, bound to its asset in `store` as a tab binds it.
fn bound_to(store: &SharedAssetBubbles, market: (&str, &str)) -> OrderflowView {
    let mut view = from_document(embedded());
    let config: quantick_stores::config::AppConfig =
        toml::from_str(include_str!("../../../config/feeds.toml")).expect("shipped feeds");
    let (binding, settings) =
        AssetBinding::bind(store.clone(), &config, market, view.look.presets(), false);
    view.bind_asset(binding, &settings);
    view
}

/// Review #19/#29: the sphere picker asks the rule tick.set asks. A mode
/// asset offers its spheres on a tick chart and not on a volume chart; an
/// asset without the mode offers none, but spheres it already wears can be
/// switched off there.
#[test]
fn the_sphere_picker_follows_the_tick_sphere_rule() {
    let texts = |view: &mut OrderflowView, tick_chart: bool| -> String {
        let ctx = egui::Context::default();
        let output = ctx.test_pass(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show_in_root(ctx, |ui| {
                view.draw_bubbles_tab(ui, tick_chart);
            });
        });
        output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.job.text.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    let store = AssetBubblesStore::default().shared();
    let mut btc = bound_to(&store, ("binance", "BTCUSDT"));
    let spheres = btc.config.volume_dots.tick_bubbles;
    assert!(spheres.is_some(), "the declared look wears spheres");
    assert!(texts(&mut btc, true).contains("quantity in BTC"));
    assert!(
        texts(&mut btc, false).contains("Tick chart spheres"),
        "a volume chart offers no presets (TickSpherePane::offered) but keeps \
         the switch-off for spheres the asset wears, as tick.set(null) does"
    );
    // Gold has no mode: every crypto market has one.
    let mut gold = bound_to(&store, ("metatrader-tickmill", "XAUUSD"));
    assert!(!texts(&mut gold, true).contains("Tick chart spheres"));
    gold.edit_config(|config| config.volume_dots.tick_bubbles = spheres);
    let offered = texts(&mut gold, true);
    assert!(offered.contains("Tick chart spheres"), "{offered}");
    assert!(!offered.contains("quantity in"), "{offered}");
    assert_eq!(gold.apply_tick_preset(None, Default::default()), Ok(true));
    assert_eq!(gold.config.volume_dots.tick_bubbles, None);
}
