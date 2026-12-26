//! `quantick-cli replay <session.csv> <rule>`: play a recorded session through
//! the same series the chart holds and print its bars with volume and delta.
//!
//! The tape is a `quantick-replay` session file, ingested in file order, so
//! the output is a pure function of the file. Only that day's prints are
//! played: the sibling context candles and the previous day are deliberately
//! not loaded. Each closed bar and the forming one are rows of one CSV, the
//! forming one labelled as such; volume and delta are the engine bar's own.
//! The first line carries the file's `side_source`, because a delta over
//! inferred aggressor sides is a reading, not the venue's report.

use std::fmt::Write as _;
use std::path::Path;

use crate::{CliError, refuse};
use quantick_chart::state::{ChartState, SpecSelector};
use quantick_engine::Bar;
use quantick_engine::bar_registry::BUILTIN_BARS;
use quantick_replay::format::{FileHeader, ParseOptions};
use quantick_replay::session::Session;
use quantick_session::series::PaneSeries;

/// A session played to its end.
pub struct Played {
    pub header: FileHeader,
    pub prints: usize,
    pub series: PaneSeries,
    pub spec: SpecSelector,
}

impl Played {
    /// The file's own `# symbol=`: a name guessed from the folder is not read as one.
    pub fn symbol(&self) -> &str {
        self.header.symbol.as_deref().unwrap_or("unknown")
    }
}

/// Play the session file at `path`, cutting bars by `rule` (`tick:3`, `volume:50`, `time:1m`).
pub fn play(path: &str, rule: &str) -> Result<Played, CliError> {
    let spec = BUILTIN_BARS
        .parse(rule)
        .map_err(|e| refuse(format!("bar rule `{rule}`: {e}")))?;
    let session = Session::load(Path::new(path), ParseOptions::default())
        .map_err(|e| refuse(e.to_string()))?;
    let mut series = PaneSeries::new(ChartState::new(spec));
    for trade in &session.trades {
        series.ingest_live(trade);
    }
    Ok(Played {
        header: session.header,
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
        "# symbol={} rule={} prints={} side_source={}\nslot,state,open_time,close_time,open,high,low,close,volume,delta,trades\n",
        played.symbol(),
        state.spec().to_config_string(),
        played.prints,
        played.header.side_source.as_deref().unwrap_or("unknown")
    );
    for (slot, bar) in state.bars().iter().enumerate() {
        row(&mut out, slot, "closed", bar);
    }
    if let Some(forming) = state.partial() {
        row(&mut out, state.bars().len(), "forming", forming);
    }
    Ok(out)
}
