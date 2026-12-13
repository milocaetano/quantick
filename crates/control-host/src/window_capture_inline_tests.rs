use super::*;
#[test]
fn interleaved_frames_keep_their_source_scene_and_target_identity() {
    let (root, child) = (WireU64::new(0), WireU64::new(7));
    let mut frames = WindowFrames::default();
    frames.arm(root, "root scene");
    frames.arm(child, "child scene");
    assert!(!frames.accept(root, child, "wrong pixels"));
    assert!(frames.accept(child, child, "child pixels"));
    frames.arm(child, "replacement scene");
    assert_eq!(frames.scene(child), Some(&"child scene"));
    assert!(frames.accept(root, root, "root pixels"));
    assert_eq!(frames.take_image(root), Some("root pixels"));
    assert_eq!(frames.take_image(child), Some("child pixels"));
    frames.retain(|window| window == child);
    assert_eq!(frames.scene(root), None);
}
