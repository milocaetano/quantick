use super::*;
use quantick_control::id::SnapshotScopeId;
#[test]
fn ordinary_snapshots_do_not_spend_image_waiter_slots() {
    let scopes = |names: &[&str]| {
        names
            .iter()
            .map(|name| SnapshotScopeId::new(*name).unwrap())
            .collect::<Vec<_>>()
    };
    assert!(!needs_painted_scopes(&scopes(&[
        "system.info",
        "workspace.summary",
        "session.paper"
    ])));
    for paint in [
        "scene.controls",
        "interaction.cursor",
        "interaction.selection",
    ] {
        assert!(needs_painted_scopes(&scopes(&["system.info", paint])));
    }
}
