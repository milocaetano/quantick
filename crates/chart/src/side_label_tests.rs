use super::*;

const UTC: TzOffset = TzOffset::new(0);
const AT: Option<i64> = Some(3_723_000);

#[test]
fn the_trail_label_says_its_clock() {
    assert_eq!(SideLabel::trail(AT, UTC).text(), "bars to 01:02:03");
    assert_eq!(
        SideLabel::trail(AT, TzOffset::new(-180)).text(),
        "bars to 22:02:03",
        "in the chart's own timezone"
    );
}

/// Each `Link` has one word, and a source with no transport has none: a
/// replay says nothing about a connection it does not have.
#[test]
fn the_tape_label_says_what_the_link_says() {
    for (link, text) in [
        (Link::Live, "prints to 01:02:03 · live"),
        (Link::Quiet, "prints to 01:02:03 · quiet"),
        (Link::Attempting, "prints to 01:02:03 · reconnecting"),
        (Link::Offline, "prints to 01:02:03 · offline"),
        (Link::NoTransport, "prints to 01:02:03"),
    ] {
        assert_eq!(SideLabel::tape(AT, UTC, Some(link)).text(), text);
    }
}

/// A session opening speaks no link yet, and a tape with nothing on it says
/// so rather than inventing a time.
#[test]
fn the_label_invents_nothing() {
    assert_eq!(SideLabel::tape(AT, UTC, None).text(), "prints to 01:02:03");
    assert_eq!(
        SideLabel::tape(None, UTC, Some(Link::Quiet)).text(),
        "no prints · quiet"
    );
    assert_eq!(SideLabel::trail(None, UTC).text(), "no bars");
}
