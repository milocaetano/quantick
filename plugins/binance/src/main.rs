//! `quantick-plugin-binance --host 127.0.0.1 --port <PORT> --secret-file <PATH>`
//! serves a session; `quantick-plugin-binance replay ...` answers one question
//! about days to replay ([`replay`]) and exits.

use std::process::ExitCode;

use quantick_plugin_binance::book_feed::book_depth;
use quantick_plugin_binance::{BinanceMarket, Options, Venue, replay, run};
use quantick_plugin_kit::cli;

#[tokio::main]
async fn main() -> ExitCode {
    cli::init_logging();

    let mut args = std::env::args().skip(1).peekable();
    if args.next_if(|argument| argument == "replay").is_some() {
        return replay::run(args).await;
    }
    let Some((host_addr, token)) = cli::session(args, "quantick-plugin-binance") else {
        return ExitCode::FAILURE;
    };
    let options = Options {
        host_addr,
        token,
        spot: Venue::public(BinanceMarket::Spot),
        futures: Venue::public(BinanceMarket::UsdM),
        // The plugin inherits quantick's environment.
        book_depth: book_depth(std::env::var("QUANTICK_BOOK_DEPTH").ok().as_deref()),
    };
    cli::exit(run(options).await)
}
