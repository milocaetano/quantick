use std::process::Command;

use super::hide_console;

/// `std` does not read the creation flags back; what can be seen, in a debug
/// and a release build alike, is that both pipes still carry the child's words.
#[test]
fn a_child_still_writes_to_its_pipes() {
    let mut command = Command::new("cmd");
    command.args(["/C", "echo said& echo failed 1>&2"]);
    hide_console(&mut command);

    let output = command.output().expect("cmd runs");

    assert!(output.status.success(), "{output:?}");
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "said");
    assert_eq!(String::from_utf8_lossy(&output.stderr).trim(), "failed");
}
