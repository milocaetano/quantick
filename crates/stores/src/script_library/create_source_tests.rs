use super::*;
use crate::script_library::ScriptLibraryPort;
#[test]
fn create_source_exclusively_publishes_exact_bytes() {
    let directory = crate::scratch::ScratchDir::new("create-source");
    let mut store = ScriptLibrary::open(&directory);
    let mut other_writer = ScriptLibrary::open(&directory);
    let doc = store.create_source("new.pine", "exact bytes\r\n").unwrap();
    for id in ["../escape.pine", "rsi.pine", "NEW.pine"] {
        assert!(store.create_source(id, "bad").is_err());
    }
    assert!(other_writer.create_source("NEW.pine", "different").is_err());
    assert_eq!(
        ScriptLibraryPort::read(&ScriptLibrary::open(&directory), "new.pine").unwrap(),
        doc
    );
}

#[test]
fn create_source_reserves_case_variants_across_concurrent_writers() {
    let directory = crate::scratch::ScratchDir::new("create-source-race");
    let barrier = std::sync::Barrier::new(2);
    let winners = std::thread::scope(|scope| {
        let handles = [("Mixed.pine", "First"), ("MIXED.pine", "Second")].map(|(id, source)| {
            let mut store = ScriptLibrary::open(&directory);
            let barrier = &barrier;
            scope.spawn(move || {
                barrier.wait();
                store.create_source(id, source)
            })
        });
        handles
            .into_iter()
            .filter_map(|handle| handle.join().unwrap().ok())
            .collect::<Vec<_>>()
    });
    assert_eq!(winners.len(), 1);
    let winner = &winners[0];
    let names: Vec<_> = std::fs::read_dir(&directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(names, [std::ffi::OsStr::new(&winner.id)]);
    assert_eq!(
        ScriptLibraryPort::read(&ScriptLibrary::open(&directory), &winner.id).unwrap(),
        *winner
    );
    assert_eq!(
        std::fs::read(directory.join(&winner.id)).unwrap(),
        winner.source.as_bytes()
    );
}

#[test]
fn write_creates_javascript_and_replaces_only_its_own_files_when_asked() {
    let directory = crate::scratch::ScratchDir::new("write-js");
    let mut store = ScriptLibrary::open(&directory);
    store.write("alarm.js", "a", false).unwrap();
    assert!(
        store.write("alarm.js", "b", false).is_err(),
        "taken, no replace"
    );
    store.write("alarm.js", "b", true).unwrap();
    assert_eq!(
        ScriptLibraryPort::read(&store, "alarm.js").unwrap().source,
        "b"
    );
    assert!(store.write("ema.pine", "x", true).is_err(), "a built-in");
    assert!(
        store.write("alarm.ts", "x", false).is_err(),
        "neither .js nor .pine"
    );
}

#[test]
fn write_replaces_a_hand_placed_file_whose_name_it_would_not_create() {
    let directory = crate::scratch::ScratchDir::new("write-hand-placed");
    std::fs::create_dir_all(&*directory).unwrap();
    std::fs::write(directory.join("my ema.js"), "a").unwrap();
    let mut store = ScriptLibrary::open(&directory);
    store.write("my ema.js", "b", true).unwrap();
    assert_eq!(
        std::fs::read(directory.join("my ema.js")).unwrap(),
        b"b".as_slice()
    );
    assert!(store.write("my sma.js", "b", true).is_err(), "a new name");
}
