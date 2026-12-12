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

use std::process::ExitCode;

mod control;
mod replay;

use quantick_engine::{
    BarBuilder, TickBarBuilder, TimeBarBuilder, VolumeBarBuilder, fixture, golden,
};
use rust_decimal::Decimal;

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

fn builder(rule: &str) -> Result<Box<dyn BarBuilder>, CliError> {
    let (kind, arg) = rule.split_once(':').ok_or_else(|| {
        refuse(format!(
            "bar rule `{rule}` must look like tick:N, volume:N or time:MS"
        ))
    })?;
    // The engine's constructors assert on a non-positive size, so the CLI
    // refuses one here and exits with a message instead of a panic.
    match kind {
        "tick" => {
            let n: u64 = arg
                .parse()
                .map_err(|e| refuse(format!("tick count: {e}")))?;
            if n == 0 {
                return Err(refuse("tick count must be at least 1"));
            }
            Ok(Box::new(TickBarBuilder::new(n)))
        }
        "volume" => {
            let units: Decimal = arg
                .parse()
                .map_err(|e| refuse(format!("volume units: {e}")))?;
            if units <= Decimal::ZERO {
                return Err(refuse("volume units must be greater than 0"));
            }
            Ok(Box::new(VolumeBarBuilder::new(units)))
        }
        "time" => {
            let ms: i64 = arg
                .parse()
                .map_err(|e| refuse(format!("time interval: {e}")))?;
            if ms <= 0 {
                return Err(refuse("time interval must be greater than 0 ms"));
            }
            Ok(Box::new(TimeBarBuilder::new(ms)))
        }
        other => Err(refuse(format!("unknown bar rule `{other}`"))),
    }
}

fn run(path: &str, rule: &str) -> Result<String, CliError> {
    let text = std::fs::read_to_string(path).map_err(|e| refuse(format!("read {path}: {e}")))?;
    let trades = fixture::parse_trades(&text).map_err(|e| refuse(e.to_string()))?;
    let mut builder = builder(rule)?;
    Ok(fixture::write_bars(&golden::replay(
        builder.as_mut(),
        &trades,
    )))
}

const USAGE: &str = "usage: quantick-cli <trades.csv> <tick:N|volume:N|time:MS>\n       quantick-cli replay <session.csv> <rule>\n       quantick-cli control <capability> <session.csv> <rule>";

fn dispatch(args: &[String]) -> Result<String, CliError> {
    match args.split_first() {
        Some((first, _)) if matches!(first.as_str(), "--help" | "-h" | "help") => {
            Ok(format!("{USAGE}\n"))
        }
        Some((first, rest)) if first == "replay" => replay::run(rest),
        Some((first, rest)) if first == "control" => control::run(rest),
        _ => match args {
            [path, rule] => run(path, rule),
            _ => Err(refuse(USAGE)),
        },
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match dispatch(&args) {
        Ok(text) => {
            print!("{text}");
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("quantick-cli: {message}");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::builder;

    #[test]
    fn a_non_positive_bar_size_is_refused_not_panicked_on() {
        for rule in ["tick:0", "volume:0", "volume:-1", "time:0", "time:-5"] {
            assert!(builder(rule).is_err(), "{rule} must be refused");
        }
        for rule in ["tick:3", "volume:5", "time:1000"] {
            assert!(builder(rule).is_ok(), "{rule} must build");
        }
    }
}
