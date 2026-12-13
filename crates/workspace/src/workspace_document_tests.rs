use super::*;
#[test]
fn complete_workspace_document_keeps_literal_wire_shape() {
    let mut workspace = Workspace::new(false, Some([1200.0, 800.0]), 2, Vec::new(), None)
        .with_replay_folder(Some("D:/tape".to_owned()))
        .with_replay_day_before(Some(false))
        .with_favorites(vec!["parallel-channel".to_owned()])
        .with_recent(vec!["D:/desk.qws.toml".to_owned()]);
    workspace.saved.push(NamedArrangement {
        name: "Desk".to_owned(),
        window: Some([900.0, 600.0]),
        active_tab: 1,
        tabs: Vec::new(),
        parked: Vec::new(),
        chrome: None,
    });
    let literal = concat!(
        "version = 3\n",
        "save_on_exit = false\n",
        "auto_save = false\n",
        "window = [\n    1200.0,\n    800.0,\n]\n",
        "active_tab = 2\n",
        "tabs = []\n",
        "replay_folder = \"D:/tape\"\n",
        "replay_day_before = false\n",
        "favorite_tools = [\"parallel-channel\"]\n",
        "recent_workspaces = [\"D:/desk.qws.toml\"]\n",
        "\n[[saved]]\n",
        "name = \"Desk\"\n",
        "window = [\n    900.0,\n    600.0,\n]\n",
        "active_tab = 1\n",
        "tabs = []\n",
    );
    assert_eq!(toml::to_string_pretty(&workspace).unwrap(), literal);
    assert_eq!(toml::from_str::<Workspace>(literal).unwrap(), workspace);
}

#[test]
fn unknown_version_is_observable_until_the_write_adapter_stamps_its_clone() {
    let original: Workspace = toml::from_str("version = 99\n").unwrap();
    assert_eq!(original.format_version(), 99);
    assert_eq!(
        original.clone().into_current_format().format_version(),
        FORMAT_VERSION
    );
    assert_eq!(original.format_version(), 99);
    assert_eq!(
        toml::from_str::<Workspace>(&toml::to_string(&original).unwrap()).unwrap(),
        original
    );
    let old: Workspace = toml::from_str("version = 3\n").unwrap();
    assert_eq!(old, Workspace::default());
    assert!(!old.save_on_exit);
    assert_eq!(old.replay_day_before, None);
    assert_eq!(old.first_market(), None);
}

#[test]
fn configuration_save_is_manual_by_default_and_preserves_explicit_opt_in() {
    let new = Workspace::default();
    assert!(!new.auto_save && !new.save_on_exit);
    let old: Workspace = toml::from_str("version=1\nauto_save=true\nsave_on_exit=true\n").unwrap();
    assert!(old.auto_save && old.save_on_exit);
}
