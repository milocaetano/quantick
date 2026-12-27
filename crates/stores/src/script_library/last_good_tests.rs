use super::*;
use crate::scratch::ScratchDir;

/// A library over `mine.js`, and the entry's index.
fn library(dir: &ScratchDir) -> (ScriptLibrary, usize) {
    std::fs::write(dir.join("mine.js"), "the file").unwrap();
    let library = ScriptLibrary::open(dir);
    let index = library.index_of("mine.js").unwrap();
    (library, index)
}

#[test]
fn a_kept_version_is_read_after_a_restart_and_leaves_the_file_and_the_list_alone() {
    let dir = ScratchDir::new("last-good");
    let (first, index) = library(&dir);
    assert_eq!(first.last_good(index), None, "nothing kept yet");
    assert!(first.keep_last_good(index, "worked").unwrap());

    let reopened = ScriptLibrary::open(&dir);
    assert_eq!(reopened.entries(), first.entries(), "a copy is no script");
    assert_eq!(reopened.last_good(index).as_deref(), Some("worked"));
    let file = std::fs::read_to_string(dir.join("mine.js")).unwrap();
    assert_eq!(file, "the file");
}

#[test]
fn the_same_text_is_not_written_again_and_a_newer_one_is() {
    let dir = ScratchDir::new("last-good-same");
    let (library, index) = library(&dir);
    library.keep_last_good(index, "one").unwrap();
    let path = dir.join(FOLDER).join("mine.js");
    let long_ago = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(86_400);
    let copy = std::fs::File::options().write(true).open(&path).unwrap();
    copy.set_modified(long_ago).unwrap();
    drop(copy);

    assert!(!library.keep_last_good(index, "one").unwrap());
    let written = std::fs::metadata(&path).unwrap().modified().unwrap();
    assert_eq!(written, long_ago);
    assert!(library.keep_last_good(index, "two").unwrap());
    assert_eq!(library.last_good(index).as_deref(), Some("two"));
    for _ in 0..2 {
        library.forget_last_good(index).unwrap();
        assert_eq!(library.last_good(index), None);
    }
}

#[test]
fn an_unreadable_copy_is_no_copy_and_the_next_good_version_replaces_it() {
    let dir = ScratchDir::new("last-good-unreadable");
    let (library, index) = library(&dir);
    std::fs::create_dir(dir.join(FOLDER)).unwrap();
    std::fs::write(dir.join(FOLDER).join("mine.js"), [0xff, 0xfe]).unwrap();
    assert_eq!(library.last_good(index), None);
    assert!(library.keep_last_good(index, "works").unwrap());
    assert_eq!(library.last_good(index).as_deref(), Some("works"));
}

#[test]
fn a_file_in_another_encoding_is_still_legible() {
    let dir = ScratchDir::new("last-good-legible");
    let (library, index) = library(&dir);
    let utf16: Vec<u8> = "strategy("
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    for bytes in [utf16, b"strategy(\"\xe9\")".to_vec()] {
        std::fs::write(dir.join("mine.js"), bytes).unwrap();
        assert!(library.legible(index).contains("strategy("));
    }
}

#[test]
fn a_built_in_keeps_no_copy() {
    let dir = ScratchDir::new("last-good-built-in");
    let (library, _) = library(&dir);
    let index = library.index_of("rsi.js").unwrap();
    assert!(!library.keep_last_good(index, "anything").unwrap());
    assert!(!dir.join(FOLDER).exists());
    assert_eq!(library.last_good(index), None);
}
