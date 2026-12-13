use super::*;

#[test]
fn edge_visibility_preserves_the_circle_and_clip() {
    let history = [[0.0, 0.0], [100.0, 100.0]];
    let disc = FlowDisc {
        center: [-10.0, 50.0],
        radius: 12.0,
    };
    assert!(disc.visible(history));
    assert!(
        !FlowDisc {
            center: [-10.0, -10.0],
            radius: 12.0
        }
        .visible(history)
    );
    assert!(!disc.visible([[100.0, 0.0], [0.0, 100.0]]));
}
