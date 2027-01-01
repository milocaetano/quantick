//! `quantick-plugin-binance --host 127.0.0.1 --port <PORT> --secret-file <PATH>`
//! serves a session; `quantick-plugin-binance replay ...` answers one question
//! about days to replay ([`replay`]) and exits.

use std::path::PathBuf;
use std::process::ExitCode;

use quantick_plugin_binance::book_feed::book_depth;
use quantick_plugin_binance::{BinanceMarket, Options, Venue, replay, run};
use tracing::error;

const USAGE: &str =
    "Usage: quantick-plugin-binance --host <ADDR> --port <PORT> --secret-file <PATH>";

/// The session's address and secret file, from what quantick appends.
fn arguments(args: impl Iterator<Item = String>) -> Option<(String, PathBuf)> {
    let (mut host, mut port, mut secret) = ("127.0.0.1".to_owned(), None, None);
    let mut args = args;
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

#[tokio::main]
async fn main() -> ExitCode {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .with_env_filter(filter)
        .init();

    let mut args = std::env::args().skip(1).peekable();
    if args.next_if(|argument| argument == "replay").is_some() {
        return replay::run(args).await;
    }
    let Some((host_addr, secret_file)) = arguments(args) else {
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
        spot: Venue::public(BinanceMarket::Spot),
        futures: Venue::public(BinanceMarket::UsdM),
        // The plugin inherits quantick's environment.
        book_depth: book_depth(std::env::var("QUANTICK_BOOK_DEPTH").ok().as_deref()),
    };
    match run(options).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            error!(error = %err, "Plugin session ended with an error");
            ExitCode::FAILURE
        }
    }
}
