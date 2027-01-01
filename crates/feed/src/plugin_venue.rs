//! The connector that starts an installed execution plugin and trades over it.
//!
//! **Contract:** a process starts only with the plugin's own grant
//! (`[broker.plugins.<id>]`), and never beside another
//! execution process that this app, or a copy over the same data folder, knows to run. One whose app died may still be on its way out:
//! it has lost its connection, after which a plugin sends nothing more. The session
//! runs on a thread owned here; everything else happens on the thread that polls the
//! venue, which waits for nothing but a small file, written about twice a minute. The venue is told the time and decides about orders;
//! only this layer reads the clock. Nobody sends an order again: a new session gets
//! new messages only.
//!
//! - A plugin that ended by itself is started by the next
//!   [`BrokerConnector::revive`], once its process is gone, at most every 2 s. After five
//!   short sessions in a row it waits for the trader.
//! - A start that failed, a process that may still run and a silence of 30 s wait
//!   for [`BrokerConnector::revive_by_hand`].
//! - After a line that nothing asks the plugin to say again, there is one new
//!   session. If that one loses such a line too, it stays: it takes no entries, but
//!   exits still go out, until the trader asks.
//! - Before a session ends, an unanswered flatten has 6 s. An exit that has yet to leave
//!   the venue, the kill switch's included, an unanswered close and a stop still
//!   owed to an entry have 7 s.
//!   Once it was told to end it takes no exit: one pressed then is refused, and the
//!   kill switch sends its own in the next session.
//! - The app exits only once [`BrokerConnector::wind_down`] says so, or it cuts an exit
//!   off. A dropped connector ends its plugin behind it, and what waits is not sent.
//!
//! The venue judges a silence by its own 6 s and by the clock alone, so after a window
//! that stood still it reads the plugin as lost, and as back once it is read again.
//!
//! Which accounts take entries is the venue's to say, by the grant's `treat_as_real`
//! and `allow_real_account` and what the plugin names. Nothing here loosens it.

mod numbers;
mod runner;

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use quantick_broker_plugin::{
    ExecEvent, ExecLink, ExecSymbols, MappedSymbol, PluginVenue, PluginVenueConfig,
};
use quantick_engine::civil::{CivilDate, TzOffset};
use quantick_plugin_host::{
    HostToPluginMsg, LaunchOptions, PluginCapabilityKind, PluginError, PluginManifest,
    generate_secret_hex,
};
use quantick_sources::config::{Mapped, PluginVenueSettings, SymbolMap};
use quantick_trading::broker::{BrokerConnector, BrokerVenue, ChartRoute};
use tracing::warn;

use crate::clock::wall_clock_ms;
use numbers::Numbers;
pub use numbers::NumbersRefused;
use runner::{Clock, Runner};

/// The public reference plugin, which trades with a fake broker.
const REFERENCE_PLUGIN: &str = "fake-exec-plugin";
const REPLAY_BLOCK: &str = "a replay is a recording - orders from it stay on the simulator";
const MISFIT_BLOCK: &str =
    "the execution plugin's symbol map does not fit this chart's feed - the log says why";
/// Whether this is a build for tests, which must reach no broker.
const REFERENCE_ONLY: bool = cfg!(any(test, debug_assertions, feature = "harness"));
/// How often a dropped connector looks whether its plugin ended.
const LOOK_EVERY: Duration = Duration::from_millis(20);
/// Hex digits of a run's own part.
const RUN_DIGITS: usize = 8;

/// Why no plugin was started.
#[derive(Debug, thiserror::Error)]
pub enum StartRefused {
    #[error("[broker.plugins.{0}] is not enabled")]
    NotGranted(String),
    #[error("plugin '{0}' is not installed, or is switched off")]
    NotInstalled(String),
    #[error("plugin '{0}' declares no execution in its manifest")]
    NoExecution(String),
    #[error("a build for tests starts the public reference plugin only, not '{0}'")]
    ReferenceOnly(String),
    #[error(transparent)]
    Numbers(#[from] NumbersRefused),
    #[error(transparent)]
    Run(#[from] PluginError),
    #[error("the plugin's thread could not be started: {0}")]
    Thread(#[from] std::io::Error),
}

/// Finds the installed and enabled plugin of an id.
type Find = Box<dyn Fn(&str) -> Option<(PluginManifest, PathBuf)>>;

/// The [`BrokerConnector`] of one execution plugin.
pub struct PluginVenueConnector {
    id: String,
    grant: PluginVenueSettings,
    /// Where the last request number is kept.
    numbers: PathBuf,
    find: Find,
    clock: Clock,
    runner: Option<Arc<Mutex<Runner>>>,
    /// Why the last [`BrokerConnector::connect`] built nothing.
    refused: Option<String>,
}

impl PluginVenueConnector {
    /// For plugin `id` under its `grant`. `numbers` is a file of its own in the
    /// app's data folder: the plugin's last request number, which must outlive the run.
    #[must_use]
    pub fn new(id: String, grant: PluginVenueSettings, numbers: PathBuf) -> Self {
        Self {
            id,
            grant,
            numbers,
            find: Box::new(crate::plugin::installed),
            clock: Arc::new(wall_clock_ms),
            runner: None,
            refused: None,
        }
    }

    /// The plugin this grant starts, if it may.
    fn plugin(&self) -> Result<(PluginManifest, PathBuf), StartRefused> {
        let id = || self.id.clone();
        if !self.grant.enabled {
            return Err(StartRefused::NotGranted(id()));
        }
        if REFERENCE_ONLY && self.id != REFERENCE_PLUGIN {
            return Err(StartRefused::ReferenceOnly(id()));
        }
        let found = (self.find)(&self.id).ok_or_else(|| StartRefused::NotInstalled(id()))?;
        let executes = found
            .0
            .capabilities
            .contains(&PluginCapabilityKind::Execution);
        if executes {
            Ok(found)
        } else {
            Err(StartRefused::NoExecution(id()))
        }
    }

    fn build(&mut self, symbol: &str) -> Result<PluginVenue, StartRefused> {
        let plugin = self.plugin()?;
        let numbers = Numbers::open(self.numbers.clone())?;
        let last = numbers.stored;
        let config = PluginVenueConfig {
            run: new_run((self.clock)())?,
            symbols: contracts(&self.grant.symbols),
            treat_as_real: self.grant.treat_as_real,
            allow_real_account: self.grant.allow_real_account,
            max_price_gap_percent: (self.grant.price_check)
                .then_some(self.grant.max_price_gap_percent),
        };
        let options = LaunchOptions {
            config: self.grant.config.clone(),
            binary_sha256: self.grant.binary_sha256.clone(),
        };
        let mut runner = Runner::new(plugin, options, Arc::clone(&self.clock), numbers);
        runner.start()?;
        let runner = Arc::new(Mutex::new(runner));
        self.runner = Some(Arc::clone(&runner));
        Ok(PluginVenue::new(config, symbol, Box::new(Link(runner)))
            .after_request(last)
            .with_stop_offset(self.grant.stop_limit_offset_ticks))
    }

    fn runner(&self) -> Option<MutexGuard<'_, Runner>> {
        self.runner.as_deref().map(lock)
    }

    /// End the plugin behind the caller. The process ends with the app if that is
    /// first: a plugin that loses its core sends nothing more.
    fn let_go(&mut self) {
        let Some(runner) = self.runner.take() else {
            return;
        };
        lock(&runner).begin_end();
        if lock(&runner).has_ended() {
            return;
        }
        let end = move || {
            while !lock(&runner).has_ended() {
                std::thread::sleep(LOOK_EVERY);
            }
        };
        let thread = std::thread::Builder::new().name("quantick-plugin-end".to_owned());
        if let Err(error) = thread.spawn(end) {
            warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "PLUGIN_EXEC_END_UNWATCHED",
                %error,
                action = "plugin_ends_with_its_connection",
                "could not start the thread that ends the execution plugin"
            );
        }
    }
}

impl BrokerConnector for PluginVenueConnector {
    fn label(&self) -> &'static str {
        "execution plugin"
    }

    /// The chart needs a contract in the grant's map, not expired today, and
    /// the host's word that the config lets it trade it.
    fn route_block(&self, chart: ChartRoute<'_>) -> Option<&'static str> {
        if chart.replay {
            return Some(REPLAY_BLOCK);
        }
        let today = CivilDate::from_ms((self.clock)(), TzOffset::new(0));
        match self.grant.symbols.resolve(chart.symbol, today) {
            Err(refused) => Some(refused.sentence()),
            Ok(_) => (!chart.feed_routes).then_some(MISFIT_BLOCK),
        }
    }

    fn connect(&mut self, symbol: &str) -> Option<Box<dyn BrokerVenue>> {
        // Its numbers stay locked until it is gone, so this may refuse once.
        self.let_go();
        match self.build(symbol) {
            Ok(venue) => {
                self.refused = None;
                Some(Box::new(venue))
            }
            Err(refused) => {
                warn!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "PLUGIN_EXEC_NOT_STARTED",
                    plugin_id = %self.id,
                    error = %refused,
                    action = "retry_when_the_list_opens",
                    "the execution plugin was not started"
                );
                self.refused = Some(refused.to_string());
                None
            }
        }
    }

    fn revive(&mut self, _symbol: &str) {
        if let Some(mut runner) = self.runner() {
            runner.ask(false);
        }
    }

    fn revive_by_hand(&mut self, _symbol: &str) {
        if let Some(mut runner) = self.runner() {
            runner.ask(true);
        }
    }

    fn trouble(&self) -> Option<String> {
        let runs = self.runner().and_then(|runner| runner.trouble.clone());
        runs.or_else(|| self.refused.clone())
    }

    fn begin_end(&mut self) {
        if let Some(mut runner) = self.runner() {
            runner.begin_end();
        }
    }

    fn has_ended(&mut self) -> bool {
        self.runner().is_none_or(|mut runner| runner.has_ended())
    }
}

impl Drop for PluginVenueConnector {
    fn drop(&mut self) {
        self.let_go();
    }
}

/// The venue's end of the plugin's sessions.
struct Link(Arc<Mutex<Runner>>);

impl ExecLink for Link {
    fn send(&mut self, session: u64, message: HostToPluginMsg) {
        lock(&self.0).send(session, message);
    }

    fn poll(&mut self, out: &mut Vec<ExecEvent>) {
        lock(&self.0).advance(out);
    }

    fn entry_block(&self) -> Option<&'static str> {
        lock(&self.0).entry_block()
    }

    fn takes_exits(&self) -> bool {
        lock(&self.0).takes_exits()
    }

    fn ends_for_good(&self) -> bool {
        lock(&self.0).ends_for_good()
    }

    fn hold_end(&mut self, hold: bool) {
        lock(&self.0).hold_end(hold);
    }
}

fn lock(runner: &Mutex<Runner>) -> MutexGuard<'_, Runner> {
    runner.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The first half of every order id of one venue: the time, and digits that tell
/// apart two that start in the same moment.
fn new_run(now_ms: i64) -> Result<String, PluginError> {
    let random: String = generate_secret_hex()?.chars().take(RUN_DIGITS).collect();
    Ok(format!("{now_ms:x}{random}"))
}

/// When a contract mapped until `day` takes no more entries: at midnight UTC after it.
#[must_use]
pub fn mapping_ends_ms(day: CivilDate) -> i64 {
    day.end_ms(TzOffset::new(0))
}

fn contracts(map: &SymbolMap) -> ExecSymbols {
    let contract = |(chart, mapped): (&str, &Mapped)| {
        let to = MappedSymbol {
            symbol: mapped.symbol.clone(),
            until_ms: mapped.until.map(mapping_ends_ms),
        };
        (chart.to_owned(), to)
    };
    map.iter().map(contract).collect()
}

#[cfg(test)]
#[path = "plugin_venue_tests.rs"]
mod tests;
