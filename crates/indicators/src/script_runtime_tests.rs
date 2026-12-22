use super::ScriptLanguage::{self, JavaScript, Pine};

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
