use super::*;
use crate::indicator_state::{SavedIndicator, SavedInput, SavedKind};

fn ema() -> SavedIndicator {
    SavedIndicator {
        kind: SavedKind::native("native.ema"),
        hidden: false,
        mouse_vertical_line: false,
        inputs: vec![SavedInput::Int(20), SavedInput::Source("close".to_owned())],
        plot_styles: Vec::new(),
    }
}

#[test]
fn the_file_round_trips_and_refuses_what_it_cannot_read() {
    let dir = crate::scratch::ScratchDir::new("layouts");
    let path = dir.join(LAYOUTS_FILE);
    assert_eq!(load(&path), Loaded::Missing);

    let mut book = LayoutBook::starter(vec![ema()]);
    let second = book.create(Some("levels")).unwrap();
    book.switch(second).unwrap();
    save(&path, &book).unwrap();
    assert_eq!(load(&path), Loaded::Book(book.clone()));
    assert!(validate(&std::fs::read_to_string(&path).unwrap()).is_ok());

    let invalid = "version = 1\nactive = 5\nnext_id = 2\n[[layouts]]\nid = 1\nname = \"a\"\n";
    assert!(validate(invalid).is_err_and(|reason| reason.to_string().contains("active")));
    assert!(validate("not = [toml").is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_unusable_file_is_kept_through_a_save() {
    let dir = crate::scratch::ScratchDir::new("layouts-kept");
    crate::versioned_store::fixture::assert_kept_through_a_save(
        &dir.join(LAYOUTS_FILE),
        |path| assert_eq!(load(path), Loaded::Refused { set_aside: true }),
        |path| assert!(save(path, &LayoutBook::starter(vec![ema()])).is_ok()),
    );
}

/// The workspaces file reads "cvd.pine" as "cvd.js": left as saved here, one
/// indicator would count as two sets when a workspace lands.
#[test]
fn a_retired_script_reads_under_its_name_of_today() {
    let dir = crate::scratch::ScratchDir::new("layouts-retired-name");
    let path = dir.join(LAYOUTS_FILE);
    let holding = |name: &str| {
        let kind = SavedKind::Script {
            name: name.to_owned(),
        };
        let mut book = LayoutBook::starter(vec![SavedIndicator { kind, ..ema() }]);
        book.make_private_copy(book.active_id()).unwrap();
        book
    };
    save(&path, &holding("cvd.pine")).unwrap();
    assert_eq!(load(&path), Loaded::Book(holding("cvd.js")));
}
