use super::*;

/// The first install is what every store reads for the rest of the run; a
/// second one cannot swap the folders under a store that already read them.
/// The only test in this binary that installs, so no other test sees it.
#[test]
fn the_first_install_holds_for_the_run() {
    install(OperatorPaths {
        replay_dir: Some("first-replay".into()),
        ..OperatorPaths::default()
    });
    install(OperatorPaths {
        replay_dir: Some("second-replay".into()),
        ..OperatorPaths::default()
    });
    assert_eq!(operator_paths().replay_dir.as_deref(), Some("first-replay"));
    assert_eq!(operator_paths().deals_dir, None);
}
