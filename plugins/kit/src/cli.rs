//! A plugin program's start and end: the log on stderr, the address and secret
//! quantick hands it, and the exit code.

use std::path::PathBuf;
use std::process::ExitCode;

use tracing::error;

/// Logs to stderr, `info` unless `RUST_LOG` says otherwise.
pub fn init_logging() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .with_env_filter(filter)
        .init();
}

/// The session's address and secret file, from what quantick appends.
fn arguments(mut args: impl Iterator<Item = String>) -> Option<(String, PathBuf)> {
    let (mut host, mut port, mut secret) = ("127.0.0.1".to_owned(), None, None);
    while let Some(flag) = args.next() {
        let value = args.next()?;
        match flag.as_str() {
            "--host" => host = value,
            "--port" => port = Some(value.parse::<u16>().ok()?),
            "--secret-file" => secret = Some(PathBuf::from(value)),
            // No settings yet: a config file quantick passes is not read.
            "--config" => {}
            _ => return None,
        }
    }
    Some((format!("{host}:{}", port?), secret?))
}

/// The address to dial and the secret to say. `None`, logged, when the
/// arguments or the secret file give none.
#[must_use]
pub fn session(args: impl Iterator<Item = String>, plugin: &str) -> Option<(String, String)> {
    let Some((host_addr, secret_file)) = arguments(args) else {
        error!("Usage: {plugin} --host <ADDR> --port <PORT> --secret-file <PATH>");
        return None;
    };
    match std::fs::read_to_string(&secret_file) {
        Ok(raw) => Some((host_addr, raw.trim().to_owned())),
        Err(err) => {
            error!(path = %secret_file.display(), error = %err, "Failed reading secret file");
            None
        }
    }
}

/// The exit code of a finished session, its error logged.
#[must_use]
pub fn exit(session: Result<(), String>) -> ExitCode {
    match session {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            error!(error = %err, "Plugin session ended with an error");
            ExitCode::FAILURE
        }
    }
}
