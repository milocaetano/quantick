use super::*;
use crate::script_library::ScriptOrigin;
fn scripts() -> Vec<ScriptEntry> {
    ["Other.pine", "EMA.pine", "ema.pine"]
        .into_iter()
        .map(|name| ScriptEntry {
            name: name.to_owned(),
            origin: ScriptOrigin::Embedded(""),
        })
        .collect()
}
#[test]
fn search_preserves_ids_and_duplicate_script_indices() {
    let picker = Picker {
        query: "  eMa  ".into(),
        ..Default::default()
    };
    let entries = picker.entries(&scripts());
    assert_eq!(
        entries.iter().map(|e| e.choice.clone()).collect::<Vec<_>>(),
        [
            Choice::Native("native.ema"),
            Choice::Script(1),
            Choice::Script(2)
        ]
    );
}
#[test]
fn categories_and_empty_results_are_honest() {
    let mut picker = Picker {
        category: Category::Scripts,
        ..Default::default()
    };
    assert_eq!(picker.entries(&scripts()).len(), 3);
    picker.category = Category::Native;
    assert!(
        picker
            .entries(&scripts())
            .iter()
            .all(|e| matches!(e.choice, Choice::Native(_)))
    );
    picker.query = "no such indicator".into();
    assert!(picker.entries(&scripts()).is_empty());
    picker.query.clear();
    picker.category = Category::Active;
    assert!(picker.entries(&scripts()).is_empty());
    assert_eq!(Category::parse("community"), None);
}
#[test]
fn repeat_open_preserves_search_and_focus_change_closes() {
    let mut picker = Picker::default();
    picker.open((5, 1));
    assert!(picker.take_focus());
    assert!(!picker.take_focus());
    picker.query = "ema".into();
    picker.open((5, 1));
    assert_eq!(picker.query, "ema");
    assert!(!picker.take_focus());
    picker.retain_target((5, 0));
    assert_eq!(picker.target, None);
    picker.open((6, 0));
    assert!(picker.query.is_empty());
    assert!(picker.take_focus());
    picker.close();
    assert_eq!(picker.target, None);
}
#[test]
fn requests_reconcile_focus_before_their_transition() {
    let mut picker = Picker::default();
    picker.apply((9, 0), Request::Open);
    picker.take_focus();
    let search = Request::Search {
        query: "cVd".into(),
        category: Category::Native,
    };
    picker.apply((9, 0), search);
    assert_eq!(
        (picker.query.as_str(), picker.category),
        ("cVd", Category::Native)
    );
    assert!(!picker.take_focus());
    picker.apply((9, 1), Request::Inspect);
    assert_eq!(picker.target, None);
}
