//! `quantick-plugin-metatrader --host 127.0.0.1 --port <PORT> --secret-file <PATH>`
//! serves one quantick session; `quantick-plugin-metatrader replay ...` answers
//! one question about days to replay and exits.

use std::process::ExitCode;

use quantick_plugin_kit::cli;
use quantick_plugin_metatrader::{Options, Settings, replay, run};

#[tokio::main]
async fn main() -> ExitCode {
    cli::init_logging();
    // Settings arrive in the environment.
    let settings = Settings::read(|name| std::env::var(name).ok());
    let mut args = std::env::args().skip(1).peekable();
    if args.next_if(|argument| argument == "replay").is_some() {
        return replay(args, &settings).await;
    }
    let Some((host_addr, token)) = cli::session(args, "quantick-plugin-metatrader") else {
        return ExitCode::FAILURE;
    };
    let options = Options {
        host_addr,
        token,
        settings,
    };
    cli::exit(run(options).await)
}
