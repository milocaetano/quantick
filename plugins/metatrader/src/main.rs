//! `quantick-plugin-metatrader --host 127.0.0.1 --port <PORT> --secret-file <PATH>`
//! serves one quantick session.

use std::process::ExitCode;

use quantick_plugin_kit::cli;
use quantick_plugin_metatrader::{Options, Settings, run};

#[tokio::main]
async fn main() -> ExitCode {
    cli::init_logging();
    let args = std::env::args().skip(1);
    let Some((host_addr, token)) = cli::session(args, "quantick-plugin-metatrader") else {
        return ExitCode::FAILURE;
    };
    let options = Options {
        host_addr,
        token,
        // Settings arrive in the environment.
        settings: Settings::read(|name| std::env::var(name).ok()),
    };
    cli::exit(run(options).await)
}
