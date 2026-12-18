//! The operator's folders hold for the run once installed.
//!
//! Alone in its binary on purpose: the install is process-wide, and any test
//! that opens a workspace runtime reads the folders, so a sibling test on
//! another thread could take the default before this one installs.

use quantick_shell_runtime::operator_home::{install, operator_paths};
use quantick_stores::launch_env::OperatorPaths;

/// The first install is what every store reads for the rest of the run; a
/// second one cannot swap the folders under a store that already read them.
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
