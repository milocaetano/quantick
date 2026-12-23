use super::*;
#[test]
fn script_copy_preserves_builtin() {
    let directory = crate::scratch::ScratchDir::new("copy");
    let mut library = ScriptLibrary::open(&directory);
    let original = ScriptLibraryPort::read(&library, "rsi.js").unwrap();
    assert!(library.save(&original).is_err());
    let mut copy = library.copy("rsi.js", "my-rsi.js").unwrap();
    assert!(!copy.read_only);
    assert_ne!(copy.id, original.id);
    copy.source = "plot(close)".into();
    library.save(&copy).unwrap();
    assert_eq!(
        ScriptLibraryPort::read(&library, "rsi.js").unwrap(),
        original
    );
    let reopened = ScriptLibrary::open(&directory);
    assert_eq!(ScriptLibraryPort::read(&reopened, &copy.id).unwrap(), copy);
    for invalid in [
        "my-rsi.js",
        "MY-RSI.js",
        "../escape.js",
        "C:/escape.js",
        "bad.js/next.js",
    ] {
        assert!(library.copy("rsi.js", invalid).is_err(), "{invalid}");
    }
    std::fs::write(directory.join("limit.js"), vec![b'x'; MAX_SOURCE_BYTES]).unwrap();
    let exact = ScriptLibrary::open(&directory);
    assert_eq!(
        ScriptLibraryPort::read(&exact, "limit.js")
            .unwrap()
            .source
            .len(),
        MAX_SOURCE_BYTES
    );
    std::fs::write(directory.join("large.js"), vec![b'x'; MAX_SOURCE_BYTES + 1]).unwrap();
    let mut reopened = ScriptLibrary::open(&directory);
    assert!(
        ScriptLibraryPort::read(&reopened, "large.js")
            .unwrap_err()
            .to_string()
            .contains("256 KiB")
    );
    assert!(reopened.copy("large.js", "large-copy.js").is_err());
    assert!(!directory.join("large-copy.js").exists());
}

/// Every door that takes a file name says what to do with a Pine one, and
/// leaves the trader's file as it was.
#[test]
fn a_pine_file_is_refused_with_the_way_out_on_load_and_on_save() {
    let directory = crate::scratch::ScratchDir::new("pine");
    std::fs::write(directory.join("mine.pine"), "plot(close)\n").unwrap();
    let mut library = ScriptLibrary::open(&directory);
    let document = ScriptDocument {
        id: "mine.pine".into(),
        title: "mine".into(),
        source: "x".into(),
        read_only: false,
    };
    let refusals = [
        ScriptLibraryPort::read(&library, "mine.pine").map(drop),
        library.save(&document),
        library.save_as("new.pine", "x").map(drop),
        library.create_source("new.PINE", "x").map(drop),
        library.write("mine.pine", "x", true).map(drop),
        library.copy("rsi.js", "rsi-copy.pine").map(drop),
    ];
    for (door, refusal) in refusals.into_iter().enumerate() {
        assert_eq!(
            refusal.expect_err("refused").to_string(),
            "Pine is no longer supported; convert the script to JavaScript (.js)",
            "door {door}"
        );
    }
    let kept = std::fs::read_to_string(directory.join("mine.pine")).unwrap();
    assert_eq!(kept, "plot(close)\n");
    assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 1);
}
