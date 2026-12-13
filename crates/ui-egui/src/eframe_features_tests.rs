//! eframe 0.38 builds with `default-features = false`, which drops the
//! system clipboard and opening links in the browser unless the workspace
//! names them; 0.29's defaults had both.

#[test]
fn eframe_keeps_the_clipboard_and_link_features() {
    let manifest: toml::Table = include_str!("../../../Cargo.toml").parse().unwrap();
    let features = &manifest["workspace"]["dependencies"]["eframe"]["features"];
    let features: Vec<_> = features
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|f| f.as_str())
        .collect();
    for needed in ["clipboard", "links"] {
        assert!(
            features.contains(&needed),
            "eframe lost its `{needed}` feature: {features:?}"
        );
    }
}
