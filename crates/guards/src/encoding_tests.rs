use super::*;

/// The join this catches, and the one it must not: a doc comment that
/// quotes a path or a line of code has a `///` in its prose too, and
/// flagging that would make the guard the thing people work around.
#[test]
fn a_welded_join_is_told_apart_from_a_doc_comment_that_quotes_one() {
    assert!(welded_doc_comments(
        "    /// A sentence that ended.    /// And the next item's own line."
    ));
    assert!(welded_doc_comments(
        "/// Ends with a comma,   /// then another."
    ));
    assert!(!welded_doc_comments(
        "/// A comment mentioning `///` inline."
    ));
    assert!(!welded_doc_comments(
        "    /// An ordinary line of documentation."
    ));
    assert!(!welded_doc_comments("// not a doc comment /// at all"));
}
