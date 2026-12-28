use std::time::Duration;

use super::{
    NOT_JAVASCRIPT, ScriptFault, TimeSpent, bars_contract, is_javascript, lock_contract,
    not_javascript, script_stem,
};

/// Only a `.pine` name is called Pine; any other is told the name to write.
#[test]
fn a_name_that_is_no_script_file_is_told_what_to_write() {
    for name in ["ema.pine", "EMA.PINE"] {
        assert_eq!(not_javascript(name), NOT_JAVASCRIPT, "{name}");
    }
    for (name, write) in [
        ("range", "\"range.js\""),
        ("range.txt", "\"range.js\""),
        (".txt", "\"name.js\""),
    ] {
        let why = not_javascript(name);
        assert!(why.ends_with(write), "{name}: {why}");
    }
}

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

/// Each half of the contract holds what its kind reads and nothing of the
/// other's; the part both share is in both.
#[test]
fn the_contract_is_cut_into_bars_and_lock() {
    let (bars, lock) = (bars_contract(), lock_contract());
    for shared in ["type Side =", "type Decimal =", "declare const input:"] {
        assert!(bars.contains(shared) && lock.contains(shared), "{shared}");
    }
    for name in [
        "declare const close:",
        "declare const book:",
        "type DataKind =",
        "declare const ta:",
        "declare let state:",
    ] {
        assert!(bars.contains(name) && !lock.contains(name), "{name}");
    }
    for name in ["declare function lock(", "type Ask =", "type LockAnswer ="] {
        assert!(lock.contains(name) && !bars.contains(name), "{name}");
    }
}
