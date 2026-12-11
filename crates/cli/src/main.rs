//! `quantick-cli` — read a trade fixture, print the closed bars as CSV.
//!
//! ```text
//! quantick-cli <trades.csv> tick:3
//! quantick-cli <trades.csv> volume:5
//! quantick-cli <trades.csv> time:1000
//! ```
//!
//! It runs the same builders the chart and the backtest run, through
//! `quantick_engine::golden::replay`, and writes them with
//! `quantick_engine::fixture::write_bars`. CI diffs the output against a
//! committed golden, so a second shell executes on every change.

use std::process::ExitCode;

use quantick_engine::{
    BarBuilder, TickBarBuilder, TimeBarBuilder, VolumeBarBuilder, fixture, golden,
};
use rust_decimal::Decimal;

fn builder(rule: &str) -> Result<Box<dyn BarBuilder>, String> {
    let (kind, arg) = rule
        .split_once(':')
        .ok_or_else(|| format!("bar rule `{rule}` must look like tick:N, volume:N or time:MS"))?;
    match kind {
        "tick" => Ok(Box::new(TickBarBuilder::new(
            arg.parse().map_err(|e| format!("tick count: {e}"))?,
        ))),
        "volume" => {
            let units: Decimal = arg.parse().map_err(|e| format!("volume units: {e}"))?;
            Ok(Box::new(VolumeBarBuilder::new(units)))
        }
        "time" => Ok(Box::new(TimeBarBuilder::new(
            arg.parse().map_err(|e| format!("time interval: {e}"))?,
        ))),
        other => Err(format!("unknown bar rule `{other}`")),
    }
}

fn run(path: &str, rule: &str) -> Result<String, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("read {path}: {e}"))?;
    let trades = fixture::parse_trades(&text).map_err(|e| e.to_string())?;
    let mut builder = builder(rule)?;
    Ok(fixture::write_bars(&golden::replay(
        builder.as_mut(),
        &trades,
    )))
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [path, rule] = args.as_slice() else {
        eprintln!("usage: quantick-cli <trades.csv> <tick:N|volume:N|time:MS>");
        return ExitCode::from(2);
    };
    match run(path, rule) {
        Ok(csv) => {
            print!("{csv}");
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("quantick-cli: {message}");
            ExitCode::from(2)
        }
    }
}
