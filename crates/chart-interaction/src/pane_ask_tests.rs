use super::*;
use crate::pane::{CanvasHit, CanvasRepeat, Effect, Intent, MenuIntent, Model, update};
use crate::pane_axis::IndicatorGesture;

fn double_click(overlay: Option<u64>, canvas: Option<CanvasHit>) -> Intent {
    Intent::ReturnToLive {
        tape: false,
        tape_live: false,
        overlay,
        canvas,
        repeat: Some(CanvasRepeat::Double),
    }
}

fn menu(choice: MenuIntent) -> Intent {
    Intent::Menu {
        choice,
        drawing: None,
    }
}

fn disclosure(double_clicked: bool) -> Intent {
    Intent::Indicator(IndicatorGesture::Disclosure {
        slot: 7,
        clicked: true,
        double_clicked,
        collapsed: false,
        minimum_height: 80.0,
    })
}

/// Each gesture that only opens something asks the window, and leaves no
/// effect for the pane to carry out; the rest ask nothing.
#[test]
fn each_intent_that_only_opens_something_becomes_its_ask() {
    let layer = ChartLayer::ALL[0];
    let rows: [(&str, Intent, Option<PaneAsk>); 12] = [
        (
            "candle double click",
            double_click(None, Some(CanvasHit::Candle)),
            Some(PaneAsk::ChartSettings),
        ),
        (
            "open canvas double click",
            double_click(None, Some(CanvasHit::Empty)),
            None,
        ),
        (
            "overlay line double click",
            double_click(Some(7), None),
            Some(PaneAsk::IndicatorSettings(7)),
        ),
        (
            "footprint settings row",
            menu(MenuIntent::OpenFootprintSettings),
            Some(PaneAsk::FootprintSettings),
        ),
        (
            "discipline row",
            menu(MenuIntent::OpenDiscipline),
            Some(PaneAsk::Discipline),
        ),
        (
            "layer settings row",
            menu(MenuIntent::OpenLayerSettings(layer)),
            Some(PaneAsk::LayerTab(layer)),
        ),
        (
            "indicator hide row",
            menu(MenuIntent::ToggleIndicatorHidden(7)),
            Some(PaneAsk::HideIndicator(7)),
        ),
        (
            "save drawing row",
            menu(MenuIntent::SetDrawingAutosave(false)),
            Some(PaneAsk::DrawingAutosave(false)),
        ),
        (
            "price inversion row",
            menu(MenuIntent::SetPriceInverted(true)),
            None,
        ),
        (
            "indicator gear",
            Intent::Indicator(IndicatorGesture::Settings(7)),
            Some(PaneAsk::IndicatorSettings(7)),
        ),
        (
            "indicator guide switch",
            Intent::Indicator(IndicatorGesture::Guide {
                slot: 7,
                enabled: true,
            }),
            Some(PaneAsk::IndicatorGuide {
                slot: 7,
                enabled: true,
            }),
        ),
        ("strip single click", disclosure(false), None),
    ];
    for (row, intent, ask) in rows {
        let mut model = Model::default();
        let effects = update(&mut model, intent);
        assert_eq!(model.take_asks(), Vec::from_iter(ask), "{row}");
        if ask.is_some() {
            assert!(effects.is_empty(), "{row}: nothing left for the pane");
        }
    }
}

/// A menu choice that is not an ask still reaches the pane as its effect.
#[test]
fn a_menu_choice_that_asks_nothing_stays_the_panes_effect() {
    let mut model = Model::default();
    let choice = MenuIntent::SetPriceInverted(true);
    assert_eq!(choice.ask(), None);
    assert_eq!(
        update(&mut model, menu(choice.clone())),
        [Effect::Menu(choice)]
    );
}

/// The window takes asks in the order asked, once; asking again before the
/// take is the same ask, as a raised flag was.
#[test]
fn take_asks_drains_once_and_a_repeated_ask_is_one() {
    let mut model = Model::default();
    model.ask(PaneAsk::ToggleFlowSettings);
    model.ask(PaneAsk::Discipline);
    model.ask(PaneAsk::ToggleFlowSettings);
    assert_eq!(
        model.take_asks(),
        [PaneAsk::ToggleFlowSettings, PaneAsk::Discipline]
    );
    assert_eq!(model.take_asks(), [], "taken once");
}
