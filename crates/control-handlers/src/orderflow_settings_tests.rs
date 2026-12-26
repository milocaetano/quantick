use super::*;
use crate::test_support::call_as_assistant;
use quantick_control_wire::orderflow_settings::SettingsSection;
use serde_json::{Value, json};

const BTC: &str = "BTCUSDT";

struct Tab {
    panel: OrderFlowPanel,
    folds: AssetFolds,
    flow_shown: bool,
    lights_offered: bool,
}

impl Tab {
    fn showing_flow(flow_shown: bool) -> Self {
        Self {
            panel: OrderFlowPanel::default(),
            folds: AssetFolds::default(),
            flow_shown,
            lights_offered: true,
        }
    }
}

impl Lend<OrderflowSettings> for Tab {
    fn lend(&mut self) -> Box<dyn OrderflowSettingsOwner + '_> {
        Box::new(self)
    }
}

impl OrderflowSettingsOwner for &mut Tab {
    fn panel_seat(&mut self, _: u64) -> Result<PanelSeat<'_>, ControlError> {
        Ok(PanelSeat {
            panel: &mut self.panel,
            folds: &mut self.folds,
            asset: BTC,
            flow_shown: self.flow_shown,
            lights_offered: self.lights_offered,
        })
    }
}

/// `C` on `tab`, decoded and encoded as the dock does.
fn call<C: Call<Tab>>(tab: &mut Tab, input: &Value) -> Result<Value, ControlError> {
    call_as_assistant::<C, _>(tab, input)
}

#[test]
fn a_section_is_optional_validated_and_nothing_else_is_taken() {
    let bare: SettingsOpenInput = serde_json::from_str(r#"{"tab_id":"1"}"#).unwrap();
    assert_eq!(bare.section, None);
    let named: SettingsOpenInput =
        serde_json::from_str(r#"{"tab_id":"1","section":"bubbles"}"#).unwrap();
    assert_eq!(named.section, Some(SettingsSection::Bubbles));
    for bad in [
        r#"{"tab_id":"1","section":"session"}"#,
        r#"{"tab_id":"1","section":2}"#,
        r#"{"tab_id":"1","width":300}"#,
        r#"{"section":"l2"}"#,
    ] {
        assert!(
            serde_json::from_str::<SettingsOpenInput>(bad).is_err(),
            "{bad}"
        );
    }
}

#[test]
fn a_fold_names_its_section_and_its_value() {
    let input: SettingsSectionInput =
        serde_json::from_str(r#"{"tab_id":"1","section":"l2","open":false}"#).unwrap();
    assert_eq!(PanelSection::from(input.section), PanelSection::L2);
    for bad in [
        r#"{"tab_id":"1","section":"l2"}"#,
        r#"{"tab_id":"1","open":true}"#,
        r#"{"tab_id":"1","section":"tape","open":true}"#,
    ] {
        assert!(
            serde_json::from_str::<SettingsSectionInput>(bad).is_err(),
            "{bad}"
        );
    }
}

#[test]
fn the_lights_name_their_tab_and_a_value_and_nothing_else() {
    let input: SettingsLightsInput = serde_json::from_str(r#"{"tab_id":"1","on":true}"#).unwrap();
    assert!(input.on);
    for bad in [
        r#"{"tab_id":"1"}"#,
        r#"{"on":true}"#,
        r#"{"tab_id":"1","on":"yes"}"#,
        r#"{"tab_id":"1","on":true,"theme":"light"}"#,
    ] {
        assert!(
            serde_json::from_str::<SettingsLightsInput>(bad).is_err(),
            "{bad}"
        );
    }
    let mut panel = OrderFlowPanel::default();
    panel.set_lights(true);
    let folds = AssetFolds::default();
    let row = TabSettingsSnapshot::read(WireU64::new(1), "BTCUSDT", (&panel, true), &folds);
    assert!(row.lights_on && row.lights_saved);
    // Saved on under a theme without a lit surface: kept, not painted.
    let dark = TabSettingsSnapshot::read(WireU64::new(1), "BTCUSDT", (&panel, false), &folds);
    assert!(!dark.lights_on && dark.lights_saved);
    let scene = scene_row(PanelControl::Lights, &panel, &folds, "BTCUSDT");
    assert_eq!(scene.0, LIGHTS_NAME);
    assert!(scene.2);
    assert_eq!(scene.4, LIGHTS_CAPABILITY_ID);
    assert_eq!(scene.5, Some(LIGHTS_DESCRIPTION));
}

#[test]
fn the_result_reads_the_panel_and_the_assets_folds() {
    let mut folds = AssetFolds::default();
    folds.set("BTCUSDT", PanelSection::L2, true);
    let mut panel = OrderFlowPanel::default();
    panel.open_on(None);
    let tab = WireU64::new(1);
    let btc = read(tab, "BTCUSDT", (&panel, true), &folds, true);
    assert!(btc.open && btc.l2_open && !btc.bubbles_open && btc.changed);
    let other = read(tab, "ETHUSDT", (&panel, true), &folds, false);
    assert!(!other.l2_open, "a fold belongs to its asset");
}

#[test]
fn open_with_a_section_expands_it_requests_the_scroll_and_a_repeat_says_so() {
    let mut tab = Tab::showing_flow(true);
    tab.folds.set(BTC, PanelSection::L2, false);
    let input = json!({"tab_id": "1", "section": "l2"});
    let first = call::<SettingsOpenInput>(&mut tab, &input).expect("opened");
    assert_eq!(first["open"], true);
    assert_eq!(first["l2_open"], true);
    assert_eq!(first["changed"], true);
    assert_eq!(first["asset"], BTC);
    let again = call::<SettingsOpenInput>(&mut tab, &input).expect("opened");
    assert_eq!(again["changed"], false);
    assert_eq!(
        tab.panel.take_request(BTC, &mut tab.folds),
        Some(PanelSection::L2)
    );
}

#[test]
fn an_unknown_section_keeps_nothing_and_a_tab_without_its_flow_pane_refuses() {
    let mut tab = Tab::showing_flow(true);
    let bad = json!({"tab_id": "1", "section": "session"});
    assert!(call::<SettingsOpenInput>(&mut tab, &bad).is_err());
    assert!(!tab.panel.is_open());

    let mut hidden = Tab::showing_flow(false);
    let input = json!({"tab_id": "1"});
    let refused = call::<SettingsOpenInput>(&mut hidden, &input).expect_err("refused");
    assert!(refused.message.contains("flow pane"));
    assert!(!hidden.panel.is_open());
}

#[test]
fn close_and_a_fold_read_back_and_retry_safely() {
    let mut tab = Tab::showing_flow(true);
    call::<SettingsOpenInput>(&mut tab, &json!({"tab_id": "1"})).expect("opened");
    let fold = json!({"tab_id": "1", "section": "bubbles", "open": true});
    let folded = call::<SettingsSectionInput>(&mut tab, &fold).expect("opened");
    assert_eq!(folded["bubbles_open"], true);
    assert_eq!(folded["changed"], true);
    let repeat = call::<SettingsSectionInput>(&mut tab, &fold).expect("folded");
    assert_eq!(repeat["changed"], false);
    let shut = call::<SettingsCloseInput>(&mut tab, &json!({"tab_id": "1"})).expect("closed");
    assert_eq!(shut["open"], false);
    assert_eq!(shut["changed"], true);
    let again = call::<SettingsCloseInput>(&mut tab, &json!({"tab_id": "1"})).expect("closed");
    assert_eq!(again["changed"], false);
}

#[test]
fn the_lights_switch_read_back_retry_safely_and_refuse_a_theme_without_them() {
    let mut tab = Tab::showing_flow(true);
    let on = json!({"tab_id": "1", "on": true});
    let first = call::<SettingsLightsInput>(&mut tab, &on).expect("lit");
    assert_eq!(first["lights_on"], true);
    assert_eq!(first["changed"], true);
    let again = call::<SettingsLightsInput>(&mut tab, &on).expect("lit");
    assert_eq!(again["lights_on"], true);
    assert_eq!(again["changed"], false);
    assert!(tab.panel.lights_on());
    let bad = json!({"tab_id": "1", "on": "bright"});
    assert!(call::<SettingsLightsInput>(&mut tab, &bad).is_err());
    assert!(tab.panel.lights_on(), "a refused call keeps nothing");
    let off = json!({"tab_id": "1", "on": false});
    let dark = call::<SettingsLightsInput>(&mut tab, &off).expect("off");
    assert_eq!(
        (dark["lights_on"].clone(), dark["changed"].clone()),
        (json!(false), json!(true))
    );

    let mut dark_theme = Tab::showing_flow(true);
    dark_theme.lights_offered = false;
    let refused = call::<SettingsLightsInput>(&mut dark_theme, &on).expect_err("refused");
    assert!(refused.message.contains("lit order-flow surface"));
    assert!(!dark_theme.panel.lights_on());
}

/// Under a theme without a lit surface the lights saved under Light read
/// as saved but not on, and off is still taken: it clears the choice.
#[test]
fn off_clears_lights_saved_under_another_theme() {
    let mut tab = Tab::showing_flow(true);
    tab.panel.set_lights(true);
    tab.lights_offered = false;
    let off = json!({"tab_id": "1", "on": false});
    let cleared = call::<SettingsLightsInput>(&mut tab, &off).expect("off is taken");
    let read = |value: &Value| {
        let field = |key: &str| value[key].as_bool().unwrap();
        [field("lights_on"), field("lights_saved"), field("changed")]
    };
    assert_eq!(read(&cleared), [false, false, true]);
    assert!(!tab.panel.lights_on());
    let again = call::<SettingsLightsInput>(&mut tab, &off).expect("off again");
    assert_eq!(read(&again), [false, false, false]);
    tab.panel.set_lights(true);
    let opened = call::<SettingsOpenInput>(&mut tab, &json!({"tab_id": "1"})).expect("opened");
    assert_eq!(read(&opened)[..2], [false, true], "saved, but not painted");
}

/// The help opens only over a flow pane on screen, closes from anywhere,
/// reads back in the result, the snapshot and the scene, and is never saved.
#[test]
fn the_help_opens_over_a_shown_flow_pane_and_reads_back() {
    let on = json!({"tab_id": "1", "on": true});
    let off = json!({"tab_id": "1", "on": false});
    let mut tab = Tab::showing_flow(true);
    for (input, open, changed) in [
        (&on, true, true),
        (&on, true, false),
        (&off, false, true),
        (&off, false, false),
        (&on, true, true),
    ] {
        let result = call::<SettingsHelpInput>(&mut tab, input).expect("taken");
        assert_eq!(result["help_open"], open);
        assert_eq!(result["changed"], changed);
        assert_eq!(result["open"], false, "the settings panel stays shut");
    }
    let row = TabSettingsSnapshot::read(WireU64::new(1), BTC, (&tab.panel, true), &tab.folds);
    assert!(row.help_open);
    let scene = scene_row(PanelControl::Help, &tab.panel, &tab.folds, BTC);
    assert_eq!((scene.0, scene.2), (HELP_NAME, true));
    assert_eq!(scene.4, HELP_CAPABILITY_ID);
    let saved = serde_json::to_value(&tab.panel).unwrap();
    assert!(saved.get("help").is_none(), "{saved}");

    let mut hidden = Tab::showing_flow(false);
    let refused = call::<SettingsHelpInput>(&mut hidden, &on).expect_err("refused");
    assert!(refused.message.contains("not showing its flow pane"));
    assert!(!hidden.panel.help_open());
    assert!(call::<SettingsHelpInput>(&mut hidden, &off).is_ok());
}
