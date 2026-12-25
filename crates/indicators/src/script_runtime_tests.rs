use std::time::Duration;

use super::{ScriptFault, TimeSpent, is_javascript, script_stem};

#[test]
fn a_script_file_name_reads_its_stem() {
    let rows = [
        ("ema.pine", None),
        ("EMA.PINE", None),
        ("flip.js", Some("flip")),
        ("Flip.JS", Some("Flip")),
        ("notes.txt", None),
        ("js", None),
    ];
    for (name, stem) in rows {
        assert_eq!(is_javascript(name), stem.is_some(), "{name}");
        assert_eq!(script_stem(name), stem, "{name}");
    }
}

#[test]
fn out_of_time_says_what_it_measured() {
    let measured = TimeSpent {
        spent: Duration::from_micros(23_400),
        limit: Duration::from_millis(20),
    };
    let rows = [
        (
            Some(measured),
            "the script ran out of time: 23.4 ms of CPU, limit 20 ms",
        ),
        (None, "the script ran out of time"),
    ];
    for (measured, text) in rows {
        let fault = ScriptFault::OutOfTime { measured };
        assert_eq!(fault.to_string(), text, "{measured:?}");
        assert_eq!(fault.code(), "JS_OUT_OF_TIME", "{measured:?}");
    }
}
