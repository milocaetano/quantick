//! How one of the `bridge` folder's scripts is started: through
//! `quantick_plugin_bridge.py`, which ends it when this program ends, with no
//! window, and killed when its handle is dropped.

use std::path::{Path, PathBuf};
use std::process::Stdio;

use tokio::process::Command;

use crate::Settings;

const SCRIPT: &str = "quantick_plugin_bridge.py";

/// The script every run starts, or why there is none.
pub(crate) fn script(settings: &Settings) -> Result<PathBuf, String> {
    let python = settings.python.to_ascii_lowercase();
    if python.ends_with(".bat") || python.ends_with(".cmd") {
        let named = &settings.python;
        return Err(format!("{named} is a batch file: name python.exe instead"));
    }
    let script = settings.bridge_dir.join(SCRIPT);
    if script.is_file() {
        Ok(script)
    } else {
        Err(format!("{} was not found", script.display()))
    }
}

/// The interpreters to try. Only the default has a second name: `py` is the
/// launcher of a Windows install whose `python` is the Store's stub.
pub(crate) fn interpreters(settings: &Settings) -> Vec<&str> {
    match settings.python.as_str() {
        "python" => vec!["python", "py"],
        named => vec![named],
    }
}

/// Whether `program` exited only to say that no Python is behind it.
pub(crate) fn no_python_behind(program: &str, code: Option<i32>) -> bool {
    matches!(
        (program, code),
        ("python" | "py", Some(9009)) | ("py", Some(103))
    )
}

pub(crate) fn command(program: &str, script: &Path, args: &[String]) -> Command {
    let mut command = Command::new(program);
    command
        .arg(script)
        .arg("--exit-with")
        .arg(std::process::id().to_string())
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    // CREATE_NO_WINDOW.
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    command
}
