use std::path::{Path, PathBuf};

/// Bytes no store parses.
pub(crate) const CORRUPT: &[u8] = b"this is not toml {{{";

/// `<file>.unreadable-<slot>` beside `path`.
pub(crate) fn kept_as(path: &Path, slot: u32) -> PathBuf {
    let mut name = path.file_name().unwrap().to_os_string();
    name.push(format!(".unreadable-{slot}"));
    path.with_file_name(name)
}

/// Write [`CORRUPT`] at `path`, run the store's `load`, then its `save`:
/// the bytes are kept at slot 1 and the save writes a fresh file.
pub(crate) fn assert_kept_through_a_save(
    path: &Path,
    load: impl FnOnce(&Path),
    save: impl FnOnce(&Path),
) {
    std::fs::write(path, CORRUPT).unwrap();
    load(path);
    assert!(!path.exists(), "the unusable file left its path");
    save(path);
    assert_eq!(
        std::fs::read(kept_as(path, 1)).unwrap(),
        CORRUPT,
        "kept byte for byte"
    );
    assert_ne!(
        std::fs::read(path).unwrap(),
        CORRUPT,
        "the save wrote a fresh file beside it"
    );
    assert!(super::notice(path).is_some(), "the trader is told");
}
