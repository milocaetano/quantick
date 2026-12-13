use super::*;
#[test]
fn replaced_closed_and_dropped_paints_cannot_publish_into_a_new_capture() {
    let window = WireU64::new(1);
    let mut frames = WindowFrames::<(), ()>::default();
    let old = frames.arm(window, ());
    let current = frames.arm(window, ());
    assert!(!old.is_active());
    assert!(!frames.accept_generation(window, window, old.generation(), ()));
    assert!(frames.accept_generation(window, window, current.generation(), ()));
    frames.take_image(window).unwrap();
    let dropped = frames.arm(window, ());
    assert!(dropped.is_active());
    drop(frames);
    assert!(!dropped.is_active());
}
