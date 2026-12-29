use super::*;
use crate::scratch::ScratchDir;

fn stored_in(file: &Path) -> u64 {
    number_in(&fs::read(file).unwrap()).unwrap()
}

/// The stored number is above every one used, whatever the clock says.
#[test]
fn a_number_is_stored_before_it_is_used_and_never_falls() {
    let dir = ScratchDir::new("request-numbers");
    let file = dir.path().join("plugin.json");
    let mut numbers = Numbers::open(file.clone()).unwrap();
    assert_eq!(numbers.stored, 0);
    numbers.settle(1_000_000).unwrap();
    let first = stored_in(&file);
    assert!(first >= 1_000_000);

    numbers.cover(first, 1_000_000);
    assert_eq!(stored_in(&file), first, "covered already");
    numbers.cover(first + 1, 1_000_000);
    let second = stored_in(&file);
    assert!(second > first);
    drop(numbers);

    // The clock was set back.
    let mut again = Numbers::open(file.clone()).unwrap();
    assert_eq!(again.stored, second);
    again.settle(5).unwrap();
    assert!(stored_in(&file) > second);
}

#[test]
fn one_session_at_a_time_holds_the_numbers() {
    let dir = ScratchDir::new("request-numbers-lock");
    let file = dir.path().join("plugin.json");
    let numbers = Numbers::open(file.clone()).unwrap();
    let session = numbers.lock();
    drop(numbers);
    let refused = Numbers::open(file.clone()).err();
    assert!(matches!(refused, Some(NumbersRefused::InUse)));
    drop(session);
    assert!(Numbers::open(file).is_ok());
}

#[test]
fn a_file_that_holds_no_number_is_refused() {
    let dir = ScratchDir::new("request-numbers-unreadable");
    for text in [
        "",
        "7",
        r#"{"version":2,"last_request":7}"#,
        r#"{"version":1,"last_request":-7}"#,
        r#"{"version":1,"last_request":18446744073709551615}"#,
    ] {
        let file = dir.path().join("plugin.json");
        fs::write(&file, text).unwrap();
        let refused = Numbers::open(file).err();
        assert!(
            matches!(refused, Some(NumbersRefused::Unreadable(_))),
            "{text}"
        );
    }
}
