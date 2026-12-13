use super::*;
#[test]
fn script_copy_preserves_builtin() {
    let directory = crate::scratch::ScratchDir::new("copy");
    let mut library = ScriptLibrary::open(&directory);
    let original = ScriptLibraryPort::read(&library, "rsi.pine").unwrap();
    assert!(library.save(&original).is_err());
    let mut copy = library.copy("rsi.pine", "my-rsi.pine").unwrap();
    assert!(!copy.read_only);
    assert_ne!(copy.id, original.id);
    copy.source = "plot(close)".into();
    library.save(&copy).unwrap();
    assert_eq!(
        ScriptLibraryPort::read(&library, "rsi.pine").unwrap(),
        original
    );
    let reopened = ScriptLibrary::open(&directory);
    assert_eq!(ScriptLibraryPort::read(&reopened, &copy.id).unwrap(), copy);
    for invalid in [
        "my-rsi.pine",
        "MY-RSI.pine",
        "../escape.pine",
        "C:/escape.pine",
        "bad.pine/next.pine",
    ] {
        assert!(library.copy("rsi.pine", invalid).is_err(), "{invalid}");
    }
    std::fs::write(directory.join("limit.pine"), vec![b'x'; MAX_SOURCE_BYTES]).unwrap();
    let exact = ScriptLibrary::open(&directory);
    assert_eq!(
        ScriptLibraryPort::read(&exact, "limit.pine")
            .unwrap()
            .source
            .len(),
        MAX_SOURCE_BYTES
    );
    std::fs::write(
        directory.join("large.pine"),
        vec![b'x'; MAX_SOURCE_BYTES + 1],
    )
    .unwrap();
    let mut reopened = ScriptLibrary::open(&directory);
    assert!(
        ScriptLibraryPort::read(&reopened, "large.pine")
            .unwrap_err()
            .to_string()
            .contains("256 KiB")
    );
    assert!(reopened.copy("large.pine", "large-copy.pine").is_err());
    assert!(!directory.join("large-copy.pine").exists());
}
