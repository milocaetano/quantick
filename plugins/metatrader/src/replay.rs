//! `quantick-plugin-metatrader replay ...`: one question about days to replay,
//! answered by `tools/export_session.py`, the built-in feed's download.
//!
//! **Contract:** the script writes the files and says the
//! [`ReplayAnswer`] lines on the stderr it inherits; nothing is translated
//! here. A cancel kills this program and the script ends with it.

use std::process::{ExitCode, Stdio};

use quantick_plugin_protocol::ReplayAnswer;

use crate::{Settings, process};

/// Answers the question in `args`, what follows `replay` on the command line.
pub async fn replay(args: impl Iterator<Item = String>, settings: &Settings) -> ExitCode {
    let why = match export(args, settings).await {
        Ok(code) => return code,
        Err(why) => why,
    };
    let failed = ReplayAnswer::Failed {
        headline: why,
        fix: Some("Install Python and the plugin's folders, then try again.".to_owned()),
        every_day: true,
        ask: None,
    };
    if let Ok(line) = serde_json::to_string(&failed) {
        eprintln!("{line}");
    }
    ExitCode::FAILURE
}

/// Run the exporter to its end, else say why it could not be started.
async fn export(
    args: impl Iterator<Item = String>,
    settings: &Settings,
) -> Result<ExitCode, String> {
    let script = process::script(settings)?;
    let args: Vec<String> = std::iter::once("export".to_owned()).chain(args).collect();
    for program in process::interpreters(settings) {
        let mut command = process::command(program, &script, &args);
        command.stderr(Stdio::inherit());
        let Ok(status) = command.status().await else {
            continue;
        };
        if process::no_python_behind(program, status.code()) {
            continue;
        }
        return Ok(if status.success() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        });
    }
    Err("no Python interpreter was found".to_owned())
}
