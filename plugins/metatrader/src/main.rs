//! `quantick-plugin-metatrader --host 127.0.0.1 --port <PORT> --secret-file <PATH>`
//! serves one quantick session.

use std::path::PathBuf;
use std::process::ExitCode;

use quantick_plugin_metatrader::{Options, Settings, run};
use tracing::error;

const USAGE: &str =
    "Usage: quantick-plugin-metatrader --host <ADDR> --port <PORT> --secret-file <PATH>";

/// The session's address and secret file, from what quantick appends.
fn arguments(mut args: impl Iterator<Item = String>) -> Option<(String, PathBuf)> {
    let (mut host, mut port, mut secret) = ("127.0.0.1".to_owned(), None, None);
    while let Some(flag) = args.next() {
        let value = args.next()?;
        match flag.as_str() {
            "--host" => host = value,
            "--port" => port = Some(value.parse::<u16>().ok()?),
            "--secret-file" => secret = Some(PathBuf::from(value)),
            // Settings arrive in the environment: no config file is read.
            "--config" => {}
            _ => return None,
        }
    }
    Some((format!("{host}:{}", port?), secret?))
}

#[tokio::main]
async fn main() -> ExitCode {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .with_env_filter(filter)
        .init();

    let Some((host_addr, secret_file)) = arguments(std::env::args().skip(1)) else {
        error!("{USAGE}");
        return ExitCode::FAILURE;
    };
    let token = match std::fs::read_to_string(&secret_file) {
        Ok(raw) => raw.trim().to_owned(),
        Err(err) => {
            error!(path = %secret_file.display(), error = %err, "Failed reading secret file");
            return ExitCode::FAILURE;
        }
    };
    let options = Options {
        host_addr,
        token,
        settings: Settings::read(|name| std::env::var(name).ok()),
    };
    match run(options).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            error!(error = %err, "Plugin session ended with an error");
            ExitCode::FAILURE
        }
    }
}
