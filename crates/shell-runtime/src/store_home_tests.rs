use quantick_paper::state::{self, FORMAT_VERSION, PaperState, STATE_FILE};
use quantick_stores::versioned_store;

quantick_test_support::scratch!();

#[test]
fn newer_paper_settings_stay_in_place_and_the_trader_is_told() {
    let path = thread_dir("paper-state-newer").join(STATE_FILE);
    let newer = format!(
        "version = {}\nselected_order_strategy = 9\n",
        FORMAT_VERSION + 1
    );
    std::fs::write(&path, &newer).unwrap();

    let opened = super::load_paper_state(&path);
    assert_eq!(opened, PaperState::default());
    state::save(&path, &opened);

    assert_eq!(std::fs::read_to_string(&path).unwrap(), newer);
    let notice = versioned_store::notice(&path).expect("the trader is told");
    assert!(notice.contains("a newer quantick wrote it"), "{notice}");
    assert!(notice.contains(STATE_FILE), "{notice}");
}

#[test]
fn only_a_newer_file_is_dealt_with() {
    for (row, text) in [
        ("current", format!("version = {FORMAT_VERSION}\n")),
        ("older", "version = 0\n".to_owned()),
        ("damaged", "not = [toml".to_owned()),
    ] {
        let path = thread_dir("paper-state-ordinary").join(format!("{row}.toml"));
        std::fs::write(&path, &text).unwrap();
        let _ = super::load_paper_state(&path);
        assert_eq!(versioned_store::notice(&path), None, "{row}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text, "{row}");
        state::save(&path, &PaperState::default());
        assert!(
            state::validate(&std::fs::read_to_string(&path).unwrap()).is_ok(),
            "{row}"
        );
    }
}

/// The shipped home is `<documents>/Quantick/<file>`.
#[test]
fn the_paper_files_ship_on_the_documents_shelf() {
    use quantick_paper::trading_lock::store::{DAY_FILE, RULES_FILE};
    for file in [STATE_FILE, RULES_FILE, DAY_FILE] {
        assert_eq!(
            quantick_stores::home::resolve_in(crate::paper_home::shelf_dir(), file),
            quantick_platform::folders::documents_dir().map_or_else(
                || std::path::PathBuf::from(file),
                |documents| documents.join("Quantick").join(file)
            ),
            "{file}"
        );
    }
}
