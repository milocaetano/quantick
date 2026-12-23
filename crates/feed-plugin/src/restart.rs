//! When a plugin whose session ended is started again.
//!
//! Contract: a few tries with growing waits, then a stop that says so. A
//! login the plugin was refused is never tried again by itself. The hub
//! starts one only after the one before is gone.

use std::pin::Pin;
use std::time::Duration;

use quantick_sources::stall::SILENT_BUDGET_MS;

use crate::PluginError;
use crate::supervisor::{PluginHello, SessionTransport, SupervisedProcess};

/// A started plugin: its `hello`, its connection and its process, which an
/// in-process fake has none of.
pub type Launched = (PluginHello, SessionTransport, Option<SupervisedProcess>);

/// Starts the plugin once; called again for every restart.
pub type Launch =
    Box<dyn Fn() -> Pin<Box<dyn Future<Output = Result<Launched, PluginError>> + Send>> + Send>;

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
}

impl Default for RestartPolicy {
    fn default() -> Self {
        Self {
            waits: [1, 2, 5, 15, 30].map(Duration::from_secs).to_vec(),
            settled: Duration::from_secs(60),
            quiet: Duration::from_millis(SILENT_BUDGET_MS.unsigned_abs()),
        }
    }
}

/// The tries spent since the plugin last held a session or the trader asked.
#[derive(Debug, Default)]
pub(crate) struct Restarts {
    pub(crate) policy: RestartPolicy,
    tries: usize,
}

impl Restarts {
    pub(crate) fn new(policy: RestartPolicy) -> Self {
        Self { policy, tries: 0 }
    }

    /// A session ended after `lived`.
    pub(crate) fn ended(&mut self, lived: Duration) {
        if lived >= self.policy.settled {
            self.tries = 0;
        }
    }

    pub(crate) fn asked(&mut self) {
        self.tries = 0;
    }

    /// The wait before the next try; `None` when they are spent.
    pub(crate) fn next_wait(&mut self) -> Option<Duration> {
        let wait = self.policy.waits.get(self.tries).copied()?;
        self.tries += 1;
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
