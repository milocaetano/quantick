//! `quantick-plugin-hyperliquid --host 127.0.0.1 --port <PORT> --secret-file <PATH>`

use std::process::ExitCode;

use quantick_plugin_hyperliquid::{HYPERLIQUID_WS_URL, Options, STARTUP_RECOVERY_TIMEOUT, run};
use quantick_plugin_kit::cli;

#[tokio::main]
async fn main() -> ExitCode {
    cli::init_logging();
    let args = std::env::args().skip(1);
    let Some((host_addr, token)) = cli::session(args, "quantick-plugin-hyperliquid") else {
        return ExitCode::FAILURE;
    };
    let options = Options {
        host_addr,
        token,
        venue_url: HYPERLIQUID_WS_URL.to_owned(),
        recovery_timeout: STARTUP_RECOVERY_TIMEOUT,
    };
    cli::exit(run(options).await)
}
