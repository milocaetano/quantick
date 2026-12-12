//! `quantick-cli` — the core's second shell: the engine, session and control
//! plane the window runs, with no window.
//!
//! ```text
//! quantick-cli <trades.csv> tick:3            engine bars from a trade fixture, CSV
//! quantick-cli replay <session.csv> tick:3    a session played: bars with volume and delta, CSV
//! quantick-cli control chart.summary <session.csv> tick:3
//!                                             a control-plane read capability, JSON
//! ```
//!
//! The first form runs the builders through `quantick_engine::golden::replay`
//! and writes them with `quantick_engine::fixture::write_bars`; `replay` and
//! `control` live in their own files. CI diffs each output against a committed
//! golden, so a second shell executes on every change.

use std::io::Write as _;
use std::process::ExitCode;

mod control;
mod replay;

use quantick_engine::{BarKind, BarSpec, fixture, golden};

/// Why the CLI refused to run; printed after `quantick-cli: ` with exit code 2.
#[derive(Debug)]
struct CliError(String);

impl std::fmt::Display for CliError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for CliError {}

fn refuse(message: impl Into<String>) -> CliError {
    CliError(message.into())
}

fn run(path: &str, rule: &str) -> Result<String, CliError> {
    let text = std::fs::read_to_string(path).map_err(|e| refuse(format!("read {path}: {e}")))?;
    let trades = fixture::parse_trades(&text).map_err(|e| refuse(e.to_string()))?;
    let spec = BarSpec::parse(rule).map_err(|e| refuse(format!("bar rule `{rule}`: {e}")))?;
    let mut builder = spec.build();
    Ok(fixture::write_bars(&golden::replay(
        builder.as_mut(),
        &trades,
    )))
}

const USAGE: &str = "usage: quantick-cli <trades.csv> <rule>\n       quantick-cli replay <session.csv> <rule>\n       quantick-cli control <capability> <session.csv> <rule>\nThe first word `replay`, `control`, `help`, `-h` or `--help` is a subcommand: pass a file of that name as ./replay.\nThe CSV mode's time rule follows the chart's grammar: time:1000 is 1000 ms, time:1m a minute.";

/// The usage with what the parsers and the registry accept, not a second list.
fn help() -> Result<String, CliError> {
    let kinds: Vec<&str> = BarKind::ALL.iter().map(|kind| kind.label()).collect();
    Ok(format!(
        "{USAGE}\n<rule> is kind:parameter, kind one of: {}\ncapabilities: {}\n",
        kinds.join(", "),
        control::capabilities()?.join(", ")
    ))
}

fn dispatch(args: &[String]) -> Result<String, CliError> {
    match args.split_first() {
        Some((first, _)) if matches!(first.as_str(), "--help" | "-h" | "help") => help(),
        Some((first, rest)) if first == "replay" => replay::run(rest),
        Some((first, rest)) if first == "control" => control::run(rest),
        _ => match args {
            [path, rule] => run(path, rule),
            _ => Err(refuse(USAGE)),
        },
    }
}

/// Write `text` to stdout whole. A reader that hung up (`| head`) is a clean exit.
fn emit(text: &str) -> ExitCode {
    let mut out = std::io::stdout().lock();
    match out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("quantick-cli: write: {e}");
            ExitCode::from(1)
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match dispatch(&args) {
        Ok(text) => emit(&text),
        Err(message) => {
            eprintln!("quantick-cli: {message}");
            ExitCode::from(2)
        }
    }
}
