//! What is known of plugin processes that were told to end.
//!
//! **Contract:** no wait for a process is without a limit. One that is let go
//! before it is seen to be gone is kept here, and [`may_still_run`] is true for
//! its plugin until then: meanwhile no execution session starts beside it.

use std::collections::BTreeMap;
use std::fmt::Debug;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::process::Child;
use tokio::time::{sleep, timeout};

/// How often a process is looked at while it is waited for.
const LOOK_EVERY: Duration = Duration::from_millis(10);

/// What ending a process needs of it. A test's process outlives its kill.
pub(crate) trait Process: Debug + Send {
    fn kill(&mut self);
    /// How it ended, once it is known to be gone. Never blocks.
    fn end(&mut self) -> Option<String>;
}

impl Process for Child {
    fn kill(&mut self) {
        let _ = self.start_kill();
    }

    fn end(&mut self) -> Option<String> {
        let status = self.try_wait().ok()??;
        Some(status.to_string())
    }
}

type LetGo = BTreeMap<String, Vec<Box<dyn Process>>>;

/// The processes let go before they were seen to be gone, by plugin.
fn let_go() -> MutexGuard<'static, LetGo> {
    static LET_GO: Mutex<LetGo> = Mutex::new(BTreeMap::new());
    LET_GO.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Forget the processes that are gone.
fn prune(let_go: &mut LetGo) {
    let_go.retain(|_, processes| {
        processes.retain_mut(|process| process.end().is_none());
        !processes.is_empty()
    });
}

/// Keep a killed process in mind until it is gone.
pub(crate) fn remember(plugin_id: &str, process: Box<dyn Process>) {
    let mut let_go = let_go();
    let_go
        .entry(plugin_id.to_owned())
        .or_default()
        .push(process);
    prune(&mut let_go);
}

/// Whether a process of `plugin_id` was let go and is not gone yet.
#[must_use]
pub fn may_still_run(plugin_id: &str) -> bool {
    let mut let_go = let_go();
    prune(&mut let_go);
    let_go.contains_key(plugin_id)
}

/// Wait at most `limit` for `end` to answer, and return what it did.
pub(crate) async fn within<T>(limit: Duration, mut end: impl FnMut() -> Option<T>) -> Option<T> {
    let waited = timeout(limit, async {
        loop {
            if let Some(ended) = end() {
                return ended;
            }
            sleep(LOOK_EVERY).await;
        }
    });
    waited.await.ok()
}

#[cfg(test)]
#[path = "process_end_tests.rs"]
pub(crate) mod process_end_tests;
