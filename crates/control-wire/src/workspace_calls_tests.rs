use super::*;
use quantick_stores::workspaces::WorkspaceColour;
use serde_json::json;

#[test]
fn a_tab_is_optional_and_a_stranger_is_refused() {
    let input: WorkspaceTabInput = serde_json::from_value(json!({})).unwrap();
    assert_eq!(input.tab_id, None);
    assert!(serde_json::from_value::<WorkspaceTabInput>(json!({"tab": 1})).is_err());
    assert!(serde_json::from_value::<WorkspaceSaveAsInput>(json!({})).is_err());
    let unnamed: WorkspaceNewInput = serde_json::from_value(json!({})).unwrap();
    assert!(unnamed.name.is_empty());
    let new: WorkspaceNewInput = serde_json::from_value(json!({"name": "Blank"})).unwrap();
    assert_eq!((new.tab_id, new.name.as_str()), (None, "Blank"));
}

/// The call names a preset or a hex code; `swap` defaults to false. The
/// words themselves are judged by the handler, which answers
/// `workspace.colour_invalid`.
#[test]
fn the_colour_call_takes_a_word_and_an_optional_swap() {
    let input: WorkspaceColourSetInput =
        serde_json::from_value(json!({"name": "Scalp", "colour": "sky"})).unwrap();
    assert_eq!((input.colour.as_str(), input.swap), ("sky", false));
    let input: WorkspaceColourSetInput =
        serde_json::from_value(json!({"name": "Scalp", "colour": "#3A7BD5", "swap": true}))
            .unwrap();
    assert_eq!((input.colour.as_str(), input.swap), ("#3A7BD5", true));
    for refused in [
        json!({"name": "Scalp"}),
        json!({"name": "Scalp", "colour": "sky", "share": true}),
    ] {
        assert!(serde_json::from_value::<WorkspaceColourSetInput>(refused).is_err());
    }
}

/// A preset reads its name, index and both values; a custom colour its
/// hex, the same in both themes.
#[test]
fn a_colour_on_the_wire_names_itself_and_its_values() {
    let sky = WorkspaceColour::preset(2).unwrap();
    assert_eq!(
        json!(WorkspaceColourDto::from(sky)),
        json!({"preset": "sky", "index": 2, "light": "#1F86BF", "dark": "#5DBDEB"})
    );
    let custom = WorkspaceColour::Custom([0x3A, 0x7B, 0xD5]);
    assert_eq!(
        json!(WorkspaceColourDto::from(custom)),
        json!({"custom": "#3A7BD5", "light": "#3A7BD5", "dark": "#3A7BD5"})
    );
}
