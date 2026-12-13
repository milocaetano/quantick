use super::*;

/// A thread's stated inputs answer for it, and lifting them leaves the
/// process's captured values — never the shell's environment.
#[test]
fn a_thread_reads_its_stated_inputs_and_nothing_else() {
    set_on_this_thread(Some(&[("QUANTICK_FEED_GAP", "9000")]));
    assert_eq!(var("QUANTICK_FEED_GAP").as_deref(), Some("9000"));
    assert_eq!(var("QUANTICK_FEED_STALL"), None, "unstated is unset");
    set_on_this_thread(None);
    assert_eq!(var("QUANTICK_FEED_GAP"), None, "a test installs nothing");
}
