use std::time::Duration;

use super::ScriptLanguage::{self, JavaScript, Pine};
use super::{ScriptFault, TimeSpent};

#[test]
fn a_file_name_reads_its_language_and_stem() {
    let rows: [(&str, Option<ScriptLanguage>, Option<&str>); 6] = [
        ("ema.pine", Some(Pine), Some("ema")),
        ("EMA.PINE", Some(Pine), Some("EMA")),
        ("flip.js", Some(JavaScript), Some("flip")),
        ("Flip.JS", Some(JavaScript), Some("Flip")),
        ("notes.txt", None, None),
        ("js", None, None),
    ];
    for (name, language, stem) in rows {
        assert_eq!(ScriptLanguage::of(name), language, "{name}");
        assert_eq!(ScriptLanguage::stem(name), stem, "{name}");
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
