use super::*;

#[test]
fn the_box_says_what_failed_why_and_where_the_log_is() {
    let what = "cannot load configuration";
    let why = "line 3: expected `=`";
    assert_eq!(
        text(what, &why, Some(Path::new("the-logs"))),
        "cannot load configuration\n\nline 3: expected `=`\n\nLog folder: the-logs"
    );
    assert_eq!(
        text(what, &why, None),
        "cannot load configuration\n\nline 3: expected `=`",
        "no folder is named when there is none"
    );
}
