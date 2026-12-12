//! `quantick-cli replay <session.csv> <rule>`: play a recorded session through
//! the same series the chart holds and print its bars with volume and delta.
//!
//! The tape is a `quantick-replay` session file; the playhead is told a fixed
//! step instead of the wall clock, so the output is a pure function of the
//! file. Each closed bar and the forming one are rows of one CSV, the forming
//! one labelled as such; volume and delta are the engine bar's own.

use std::fmt::Write as _;
use std::path::Path;

use crate::{CliError, refuse};
use quantick_chart::state::{ChartState, SpecSelector};
use quantick_engine::{Bar, BarSpec};
use quantick_replay::clock::{MAX_SPEED, PlaybackConfig, Playhead};
use quantick_replay::format::ParseOptions;
use quantick_replay::session::Session;
use quantick_session::series::PaneSeries;

/// Market time the playhead is told has passed per step; with the maximum
/// speed it crosses an idle gap of any length in a few steps.
const STEP_WALL_MS: f64 = 1_000.0;

/// A session played to its end.
pub struct Played {
    pub symbol: String,
    pub prints: usize,
    pub series: PaneSeries,
    pub spec: SpecSelector,
}

/// Play the session file at `path`, cutting bars by `rule` (`tick:3`, `volume:50`, `time:1m`).
pub fn play(path: &str, rule: &str) -> Result<Played, CliError> {
    let spec = BarSpec::parse(rule).map_err(|e| refuse(format!("bar rule `{rule}`: {e}")))?;
    let session = Session::load(Path::new(path), ParseOptions::default())
        .map_err(|e| refuse(e.to_string()))?;
    let mut series = PaneSeries::new(ChartState::new(spec));
    let config = PlaybackConfig {
        speed: MAX_SPEED,
        ..PlaybackConfig::default()
    };
    let mut head = Playhead::new(&session.trades, config);
    head.play();
    while !head.is_finished() {
        let batch = head.advance(&session.trades, STEP_WALL_MS);
        for trade in &session.trades[batch.range()] {
            series.ingest_live(trade);
        }
    }
    Ok(Played {
        symbol: session.symbol,
        prints: session.trades.len(),
        series,
        spec: SpecSelector::new(spec),
    })
}

fn row(out: &mut String, slot: usize, state: &str, bar: &Bar) {
    let _ = writeln!(
        out,
        "{slot},{state},{},{},{},{},{},{},{},{},{}",
        bar.open_time,
        bar.close_time,
        bar.open,
        bar.high,
        bar.low,
        bar.close,
        bar.volume(),
        bar.delta(),
        bar.trade_count
    );
}

/// The `replay` subcommand: `<session.csv> <rule>` in, the bars CSV out.
pub fn run(args: &[String]) -> Result<String, CliError> {
    let [path, rule] = args else {
        return Err(refuse("usage: quantick-cli replay <session.csv> <rule>"));
    };
    let played = play(path, rule)?;
    let state = &played.series.state;
    let mut out = format!(
        "# symbol={} rule={} prints={}\nslot,state,open_time,close_time,open,high,low,close,volume,delta,trades\n",
        played.symbol,
        state.spec().to_config_string(),
        played.prints
    );
    for (slot, bar) in state.bars().iter().enumerate() {
        row(&mut out, slot, "closed", bar);
    }
    if let Some(forming) = state.partial() {
        row(&mut out, state.bars().len(), "forming", forming);
    }
    Ok(out)
}
