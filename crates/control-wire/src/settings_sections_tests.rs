use super::*;

fn labels(section: SettingsSection) -> Vec<&'static str> {
    section.rows().iter().map(|row| row.label()).collect()
}

#[test]
fn each_section_holds_the_rows_of_the_brief() {
    assert_eq!(
        labels(SettingsSection::Display),
        ["Appearance…", "Timezone", "Perf readings"]
    );
    assert_eq!(
        labels(SettingsSection::Data),
        [
            "Progressive venue history",
            "Venue candles on charts cut by trades"
        ]
    );
    assert_eq!(
        labels(SettingsSection::Recording),
        ["Record deals by default"]
    );
    assert_eq!(
        labels(SettingsSection::AgentAccess),
        ["Local agent access", "Manage clients…"]
    );
}

#[test]
fn the_window_opens_on_display_and_lists_the_sections_in_order() {
    assert_eq!(SettingsSection::default(), SettingsSection::Display);
    let titles = SettingsSection::ALL.map(SettingsSection::title);
    assert_eq!(titles, ["Display", "Data", "Recording", "Agent access"]);
}

#[test]
fn a_section_token_on_the_wire_names_its_scene_control() {
    for section in SettingsSection::ALL {
        let token = serde_json::to_value(section).unwrap();
        let token = token.as_str().unwrap();
        assert_eq!(section.control_id(), format!("settings.section.{token}"));
    }
}
