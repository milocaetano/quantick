//! When a plugin whose session ended is started again.
//!
//! Contract: a few tries with growing waits, then a stop that says so. The
//! plugin logs in to an account a venue may block, and need not say when it
//! is refused: only live market data proves a login. A plugin the trader
//! started is started again only once it delivered, and a try that dies
//! before it does is one of [`MAX_BARREN`]. The hub starts one only after
//! the one before is gone.

use std::pin::Pin;
use std::time::{Duration, Instant};

use quantick_sources::stall::SILENT_BUDGET_MS;

use crate::PluginError;
use crate::supervisor::{PluginHello, SessionTransport, SupervisedProcess};

/// A started plugin: its `hello`, its connection and its process, which an
/// in-process fake has none of.
pub type Launched = (PluginHello, SessionTransport, Option<SupervisedProcess>);

/// Starts the plugin once; called again for every restart.
pub type Launch =
    Box<dyn Fn() -> Pin<Box<dyn Future<Output = Result<Launched, PluginError>> + Send>> + Send>;

/// After a start, or the plugin asking for the trader, the least time before
/// a press starts it again, unless live market data proves the login first:
/// quick presses must not add up to refused logins.
pub const REFUSED_HOLD: Duration = Duration::from_secs(10);

/// Data this soon after the plugin asked for the trader was on its way before
/// and proves no login.
pub(crate) const IN_FLIGHT: Duration = Duration::from_secs(1);

/// The seconds left until `until`, rounded up; `None` once it passed.
#[must_use]
pub fn seconds_left(until: Instant) -> Option<u64> {
    let left = until.checked_duration_since(Instant::now())?;
    let seconds = left.as_secs() + u64::from(left.subsec_nanos() > 0);
    (seconds > 0).then_some(seconds)
}

/// The words beside Reconnect while a press would not start the plugin.
#[must_use]
pub fn held_step(next_step: &str, left: u64) -> String {
    format!("{next_step} You can press Reconnect in {left} s.")
        .trim_start()
        .to_owned()
}

/// Tries in a row that may die before any live market data came.
const MAX_BARREN: usize = 2;

/// How a plugin that ended is started again.
#[derive(Debug, Clone)]
pub struct RestartPolicy {
    /// The wait before each try; past the last one the plugin stays stopped.
    pub waits: Vec<Duration>,
    /// A session that lived this long gives every try back.
    pub settled: Duration,
    /// Without market data for this long, a pressed Reconnect starts a
    /// running plugin again: when the chart calls its feed quiet.
    pub quiet: Duration,
    /// See [`REFUSED_HOLD`].
    pub hold: Duration,
}

impl Default for RestartPolicy {
    fn default() -> Self {
        Self {
            waits: [1, 2, 5, 15, 30].map(Duration::from_secs).to_vec(),
            settled: Duration::from_secs(60),
            quiet: Duration::from_millis(SILENT_BUDGET_MS.unsigned_abs()),
            hold: REFUSED_HOLD,
        }
    }
}

/// The tries spent since the plugin last held a session or the trader asked.
#[derive(Debug, Default)]
pub(crate) struct Restarts {
    pub(crate) policy: RestartPolicy,
    tries: usize,
    /// Deaths in a row before any live market data.
    barren: usize,
    /// The hub started the plugin last, not the trader.
    own: bool,
}

impl Restarts {
    pub(crate) fn new(policy: RestartPolicy) -> Self {
        Self {
            policy,
            ..Self::default()
        }
    }

    /// A session ended after `lived`, having `delivered` live market data.
    pub(crate) fn ended(&mut self, lived: Duration, delivered: bool) {
        if !delivered {
            self.barren += 1;
            return;
        }
        self.barren = 0;
        if lived >= self.policy.settled {
            self.tries = 0;
        }
    }

    /// The trader starts the plugin.
    pub(crate) fn asked(&mut self) {
        (self.tries, self.barren, self.own) = (0, 0, false);
    }

    /// The last start brought no live market data.
    pub(crate) const fn is_barren(&self) -> bool {
        self.barren > 0
    }

    /// The wait before the next try; `None` when there is none.
    pub(crate) fn next_wait(&mut self) -> Option<Duration> {
        if self.barren >= MAX_BARREN || (self.is_barren() && !self.own) {
            return None;
        }
        let wait = self.policy.waits.get(self.tries).copied()?;
        self.tries += 1;
        self.own = true;
        Some(wait)
    }
}

/// Whether starting again can cure `error`. A plugin that is missing, speaks
/// another protocol or fails its secret stays so.
pub(crate) fn may_pass(error: &PluginError) -> bool {
    matches!(
        error,
        PluginError::Socket { .. }
            | PluginError::HelloTimeout { .. }
            | PluginError::ClosedBeforeHello { .. }
            | PluginError::Bind { .. }
            | PluginError::LocalAddr { .. }
            | PluginError::Accept { .. }
            | PluginError::ConnectTimeout { .. }
            | PluginError::ExitedBeforeConnect { .. }
    )
}
