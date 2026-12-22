use super::*;

/// The entries of one folder in a tree that exists only here.
fn folder(entries: Vec<io::Result<(&str, Kind)>>) -> Entries {
    Ok(entries
        .into_iter()
        .map(|entry| entry.map(|(name, kind)| (OsString::from(name), kind)))
        .collect())
}

fn walked(read: &dyn Fn(&str) -> Entries, links: Links) -> (Vec<String>, Vec<String>) {
    let mut listing = Listing::default();
    descend(
        read,
        "crates",
        links,
        &outside_target,
        &|path| path.ends_with(".rs"),
        &mut listing,
    );
    let missed = listing.missed.iter().map(Missed::to_string).collect();
    (listing.files, missed)
}

fn denied() -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, "denied")
}

#[test]
fn a_nested_folder_that_cannot_be_listed_is_missed_and_the_rest_is_still_read() {
    let read = |dir: &str| match dir {
        "crates" => folder(vec![
            Ok(("z.rs", Kind::File)),
            Ok(("locked", Kind::Folder)),
            Ok(("open", Kind::Folder)),
        ]),
        "crates/open" => folder(vec![Ok(("a.rs", Kind::File))]),
        "crates/locked" => Err(denied()),
        other => panic!("walked {other}"),
    };
    let (files, missed) = walked(&read, Links::Follow);
    assert_eq!(files, ["crates/open/a.rs", "crates/z.rs"]);
    assert_eq!(
        missed,
        ["crates/locked/: directory could not be listed: denied"]
    );
}

#[test]
fn an_entry_that_fails_is_missed_and_its_siblings_are_still_read() {
    let read = |_: &str| folder(vec![Ok(("a.rs", Kind::File)), Err(denied())]);
    let (files, missed) = walked(&read, Links::Follow);
    assert_eq!(files, ["crates/a.rs"]);
    assert_eq!(missed, ["crates/: an entry could not be read: denied"]);
}

#[test]
fn a_folder_nobody_enters_is_not_listed() {
    let read = |dir: &str| match dir {
        "crates" => folder(vec![
            Ok(("target", Kind::Folder)),
            Ok(("notes.md", Kind::File)),
        ]),
        other => panic!("walked {other}"),
    };
    assert_eq!(walked(&read, Links::Follow), (vec![], vec![]));
}

#[test]
fn a_link_is_skipped_or_refused_as_the_guard_asks() {
    let read = |_: &str| folder(vec![Ok(("linked", Kind::Link))]);
    assert_eq!(walked(&read, Links::Skip), (vec![], vec![]));
    assert_eq!(
        walked(&read, Links::Refuse).1,
        ["crates/linked: unsupported source symlink"]
    );
}
