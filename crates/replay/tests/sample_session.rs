//! The sample session in `examples/replay` is what its generator writes, and
//! the replay browser's scan finds it.

use std::path::Path;

use quantick_replay::{ParseOptions, Session, scan};

#[allow(dead_code)] // `main` writes the file; the tests only read it.
#[path = "../examples/sample_session.rs"]
mod sample_session;

use sample_session::{FILE, FOLDER, PRINTS, SYMBOL};

#[test]
fn the_committed_sample_is_what_the_generator_writes() {
    let committed = std::fs::read(Path::new(FOLDER).join(FILE)).expect("the sample is committed");
    let generated = sample_session::sample_session();
    let differs = generated
        .as_bytes()
        .split(|byte| *byte == b'\n')
        .zip(committed.split(|byte| *byte == b'\n'))
        .position(|(generated, committed)| generated != committed);
    assert!(
        generated.as_bytes() == committed,
        "first differing line index: {differs:?}; to rewrite the file: \
         cargo run -p quantick-replay --example sample_session"
    );
}

#[test]
fn the_sample_folder_scans_as_one_playable_day() {
    let library = scan(Path::new(FOLDER));
    assert!(library.problems.is_empty(), "{:?}", library.problems);
    assert_eq!(library.symbols(), [SYMBOL]);
    assert_eq!(library.sessions.len(), 1);
    let entry = &library.sessions[0];
    assert_eq!(entry.label(), "SYNTHETIC · 2000-01-01");
    assert_eq!(entry.side_source.as_deref(), Some("synthetic"));

    let session = Session::load(&entry.path, ParseOptions::default()).expect("the sample loads");
    assert_eq!(session.trades.len() as u64, PRINTS);
}
