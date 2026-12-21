use super::recovered;
use std::sync::{Arc, Mutex};

#[test]
fn a_mailbox_poisoned_by_a_panicking_holder_still_reads_its_last_value() {
    let mailbox = Arc::new(Mutex::new(7_u32));
    let holder = Arc::clone(&mailbox);
    let joined = std::thread::spawn(move || {
        let _held = holder.lock().expect("fresh lock");
        panic!("poison the mailbox on purpose");
    })
    .join();
    assert!(joined.is_err(), "the holder thread must have panicked");
    assert!(mailbox.is_poisoned(), "the fixture must poison the mailbox");
    assert_eq!(
        *recovered(&mailbox),
        7,
        "a poisoned mailbox keeps its value"
    );
}
