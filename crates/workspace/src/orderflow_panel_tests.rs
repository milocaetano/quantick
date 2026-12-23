use super::*;

const BTC: &str = "BTCUSDT";

/// The lights travel with the tab: off says nothing, on is written and read
/// back, and a file written before them opens with them off.
#[test]
fn the_lights_round_trip_with_the_tab_and_off_is_not_written() {
    let mut panel = OrderFlowPanel::default();
    assert!(!panel.lights_on());
    assert!(toml::to_string(&panel).unwrap().is_empty());
    assert!(panel.set_lights(true));
    assert!(!panel.set_lights(true), "a repeat moves nothing");
    assert!(!panel.is_default());
    let written = toml::to_string(&panel).unwrap();
    assert_eq!(written.trim(), "lights = true");
    let read: OrderFlowPanel = toml::from_str(&written).unwrap();
    assert!(read.lights_on());
    let old: OrderFlowPanel = toml::from_str("open = true").unwrap();
    assert!(!old.lights_on() && old.is_open());
    assert!(panel.set_lights(false));
    assert!(panel.is_default());
    assert_eq!(PanelControl::Lights.id_in_header(), "lights");
}
const ETH: &str = "ETHUSDT";

#[test]
fn both_sections_start_folded_and_an_open_one_belongs_to_its_asset() {
    let mut folds = AssetFolds::default();
    for section in PanelSection::ALL {
        assert!(!folds.section_open(BTC, section));
    }
    assert!(folds.set(BTC, PanelSection::Bubbles, true));
    assert!(folds.section_open(BTC, PanelSection::Bubbles));
    assert!(!folds.section_open(BTC, PanelSection::L2));
    assert!(!folds.section_open(ETH, PanelSection::Bubbles));
}

#[test]
fn a_repeat_moves_nothing_and_the_default_is_not_stored() {
    let mut folds = AssetFolds::default();
    assert!(!folds.set(BTC, PanelSection::L2, false));
    assert!(folds.is_empty());
    assert!(folds.set(BTC, PanelSection::L2, true));
    assert!(!folds.set(BTC, PanelSection::L2, true));
    assert!(folds.set(BTC, PanelSection::L2, false));
    assert!(folds.is_empty(), "back at the default, nothing to say");
}

#[test]
fn opening_on_a_section_expands_it_once_and_lands_it_over_a_bounded_run_of_frames() {
    let mut folds = AssetFolds::default();
    folds.set(BTC, PanelSection::L2, false);
    let mut panel = OrderFlowPanel::default();
    assert!(panel.open_on(Some(PanelSection::L2)));
    assert!(panel.is_open());
    assert_eq!(
        panel.take_request(BTC, &mut folds),
        Some(PanelSection::L2),
        "the frame scrolls to it"
    );
    assert!(folds.section_open(BTC, PanelSection::L2));
    folds.set(BTC, PanelSection::L2, false);
    for _ in 1..LANDING_FRAMES {
        assert_eq!(panel.take_request(BTC, &mut folds), Some(PanelSection::L2));
    }
    assert!(
        !folds.section_open(BTC, PanelSection::L2),
        "a hand's fold stands: only the first frame expands"
    );
    assert_eq!(panel.take_request(BTC, &mut folds), None, "and it ends");
}

#[test]
fn a_header_has_landed_on_the_viewports_top_or_just_under_it() {
    let (top, spacing) = (135.0, 3.0);
    assert!(section_landed(138.0, top, spacing), "a scrolled header");
    assert!(section_landed(135.0, top, spacing), "the first header");
    assert!(section_landed(138.9, top, spacing));
    assert!(!section_landed(196.0, top, spacing), "L2's tail above it");
    assert!(!section_landed(120.0, top, spacing), "scrolled past");
    let landing = Some((PanelSection::Bubbles, top, spacing));
    assert!(still_landing(landing, PanelSection::Bubbles, 196.0));
    assert!(!still_landing(landing, PanelSection::Bubbles, 138.0));
    assert!(
        !still_landing(landing, PanelSection::L2, 196.0),
        "not asked"
    );
    assert!(!still_landing(None, PanelSection::Bubbles, 196.0));
}

#[test]
fn a_hand_ends_the_landing() {
    let mut folds = AssetFolds::default();
    let mut panel = OrderFlowPanel::default();
    panel.open_on(Some(PanelSection::Bubbles));
    assert!(panel.take_request(BTC, &mut folds).is_some());
    panel.hand_moved(false);
    assert!(panel.take_request(BTC, &mut folds).is_some(), "no hand");
    panel.hand_moved(true);
    assert_eq!(panel.take_request(BTC, &mut folds), None);
}

#[test]
fn a_fold_or_a_close_ends_the_landing() {
    let mut folds = AssetFolds::default();
    let mut panel = OrderFlowPanel::default();
    panel.open_on(Some(PanelSection::L2));
    panel.take_request(BTC, &mut folds);
    panel.drop_request(PanelSection::Bubbles);
    assert!(
        panel.take_request(BTC, &mut folds).is_some(),
        "not that one"
    );
    panel.drop_request(PanelSection::L2);
    assert_eq!(panel.take_request(BTC, &mut folds), None);
    panel.open_on(Some(PanelSection::L2));
    panel.take_request(BTC, &mut folds);
    panel.close();
    assert_eq!(panel.take_request(BTC, &mut folds), None);
}

#[test]
fn opening_again_says_nothing_opened_and_keeps_a_new_request() {
    let mut panel = OrderFlowPanel::default();
    assert!(panel.open_on(None));
    assert!(!panel.open_on(Some(PanelSection::Bubbles)));
    let mut folds = AssetFolds::default();
    assert_eq!(
        panel.take_request(BTC, &mut folds),
        Some(PanelSection::Bubbles)
    );
}

#[test]
fn a_closed_panel_forgets_its_request() {
    let mut panel = OrderFlowPanel::default();
    panel.open_on(Some(PanelSection::L2));
    assert!(panel.close());
    assert!(!panel.is_open());
    assert_eq!(panel.take_request(BTC, &mut AssetFolds::default()), None);
    assert!(!panel.close(), "closing twice moves nothing");
}

#[test]
fn a_fold_after_an_open_on_that_section_stands() {
    let mut folds = AssetFolds::default();
    let mut panel = OrderFlowPanel::default();
    panel.open_on(Some(PanelSection::L2));
    panel.drop_request(PanelSection::Bubbles);
    panel.drop_request(PanelSection::L2);
    folds.set(BTC, PanelSection::L2, false);
    assert_eq!(panel.take_request(BTC, &mut folds), None);
    assert!(!folds.section_open(BTC, PanelSection::L2));
}

#[test]
fn the_width_stays_inside_the_dock_range() {
    let mut panel = OrderFlowPanel::default();
    panel.remember_width(900.0);
    assert_eq!(panel.width(), PANEL_MAX_WIDTH_PX);
    panel.remember_width(10.0);
    assert_eq!(panel.width(), PANEL_MIN_WIDTH_PX);
    panel.remember_width(300.0);
    assert_eq!(panel.width(), 300.0);
}

#[test]
fn the_panel_needs_room_for_a_chart_beside_it() {
    assert!(OrderFlowPanel::fits(
        PANEL_MIN_WIDTH_PX + CHART_BESIDE_PANEL_MIN_PX
    ));
    assert!(!OrderFlowPanel::fits(
        PANEL_MIN_WIDTH_PX + CHART_BESIDE_PANEL_MIN_PX - 1.0
    ));
}

#[test]
fn a_file_keeps_what_it_should_and_nothing_else() {
    let mut panel = OrderFlowPanel::default();
    assert!(panel.is_default());
    panel.open_on(Some(PanelSection::L2));
    panel.remember_width(300.0);
    let text = toml::to_string(&panel).unwrap();
    let back: OrderFlowPanel = toml::from_str(&text).unwrap();
    assert!(back.is_open());
    assert_eq!(back.width(), 300.0);
    let mut no_request = AssetFolds::default();
    let mut back = back;
    assert_eq!(
        back.take_request(BTC, &mut no_request),
        None,
        "a request is this session's, never the file's"
    );
}

#[test]
fn a_fold_an_older_file_wrote_keeps_its_meaning() {
    let folds: AssetFolds = toml::from_str(
        "[BTCUSDT]\nl2 = true\nbubbles = false\n[ETHUSDT]\nl2 = false\nbubbles = false\n",
    )
    .unwrap();
    assert!(folds.section_open(BTC, PanelSection::L2));
    assert!(!folds.section_open(BTC, PanelSection::Bubbles));
    for section in PanelSection::ALL {
        assert!(!folds.section_open(ETH, section));
    }
}
