//! Agent orientation names the live discovery entry point rather than a
//! committed capability list, which is rendered on demand.
#![allow(clippy::unwrap_used)]

use std::fs;

use quantick_guards::workspace_root;

#[test]
fn agent_orientation_names_the_live_discovery_entry_point() {
    let agents = fs::read_to_string(workspace_root().join("AGENTS.md")).unwrap();
    assert!(agents.contains("`quantick_describe`"));
}
