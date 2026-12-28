use super::*;

#[test]
fn a_note_has_a_trade_words_and_at_most_500_characters() {
    let storage = PLUGIN.storage.expect("it keeps notes");
    let (longest, too_long) = ("\u{e9}".repeat(500), "\u{e9}".repeat(501));
    for (trade, note, refused) in [
        ("WINZ26 10:04", "Entered late.", None),
        ("1", &longest, None),
        ("1", &too_long, Some("the note has 501 characters")),
        ("--", "Entered late.", Some("the key names the trade")),
        ("1", " \n", Some("the note has no words")),
    ] {
        let said = (storage.refuses)(trade, note);
        assert_eq!(said.is_some(), refused.is_some(), "{trade}: {said:?}");
        assert!(said.unwrap_or_default().contains(refused.unwrap_or("")));
    }
    assert_eq!(PLUGIN.doors(), ["storage"]);
}
