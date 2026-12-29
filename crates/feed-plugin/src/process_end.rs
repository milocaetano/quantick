//! Ends a plugin process and waits for that, never without a limit.
//!
//! **Contract:** a process this crate waits for ends through [`kill`]. One that
//! outlives the limit is kept here, and [`may_still_run`] is true for its plugin
//! until it is seen to be gone: meanwhile no execution session starts beside it.
//! A handle dropped instead kills without waiting, and is not known here.

use std::collections::BTreeMap;
use std::fmt::Debug;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::process::Child;
use tokio::time::{sleep, timeout};
use tracing::warn;

use crate::PluginError;

/// How long a killed process may take to be gone.
pub(crate) const KILL_TIMEOUT: Duration = Duration::from_secs(2);

/// How often a process is looked at while it is waited for.
const LOOK_EVERY: Duration = Duration::from_millis(10);

/// What ending a process needs of it. A test's process outlives its kill.
pub(crate) trait Process: Debug + Send {
    fn kill(&mut self);
    /// Whether it is known to be gone. Never blocks.
    fn is_gone(&mut self) -> bool;
}

impl Process for Child {
    fn kill(&mut self) {
        let _ = self.start_kill();
    }

    fn is_gone(&mut self) -> bool {
        matches!(self.try_wait(), Ok(Some(_)))
    }
}

type Outlived = BTreeMap<String, Vec<Box<dyn Process>>>;

/// The processes that outlived their kill, by plugin.
fn outlived() -> MutexGuard<'static, Outlived> {
    static OUTLIVED: Mutex<Outlived> = Mutex::new(BTreeMap::new());
    OUTLIVED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether a process of `plugin_id` outlived its kill and is not gone yet.
pub(crate) fn may_still_run(plugin_id: &str) -> bool {
    let mut outlived = outlived();
    let Some(processes) = outlived.get_mut(plugin_id) else {
        return false;
    };
    processes.retain_mut(|process| !process.is_gone());
    !processes.is_empty()
}

/// Wait at most `limit` for the end of `process`, and say whether it came.
pub(crate) async fn gone_within(process: &mut dyn Process, limit: Duration) -> bool {
    let gone = async {
        while !process.is_gone() {
            sleep(LOOK_EVERY).await;
        }
    };
    timeout(limit, gone).await.is_ok()
}

/// Kill `process`, wait at most `limit` and say whether it is gone.
pub(crate) async fn kill(plugin_id: &str, mut process: Box<dyn Process>, limit: Duration) -> bool {
    process.kill();
    let gone = gone_within(process.as_mut(), limit).await;
    if !gone {
        warn!(plugin_id, "a killed plugin process may still be running");
        let mut outlived = outlived();
        outlived
            .entry(plugin_id.to_owned())
            .or_default()
            .push(process);
    }
    gone
}

/// End the process of a start that failed with `error`, which then also says
/// when the process may still run.
pub(crate) async fn failed_start(
    plugin_id: &str,
    process: Box<dyn Process>,
    limit: Duration,
    error: PluginError,
) -> PluginError {
    if kill(plugin_id, process, limit).await {
        return error;
    }
    PluginError::StartOutlived(Box::new(error))
}

#[cfg(test)]
#[path = "process_end_tests.rs"]
pub(crate) mod process_end_tests;
