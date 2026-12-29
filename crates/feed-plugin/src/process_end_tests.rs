use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::time::Duration;

use super::{Process, failed_start, kill, may_still_run};
use crate::PluginError;

/// Longer than any test waits.
pub(crate) const LONG: Duration = Duration::from_secs(60);
pub(crate) const SHORT: Duration = Duration::from_millis(30);

/// A process that is gone when the test says so, killed or not.
#[derive(Debug, Clone, Default)]
pub(crate) struct Stuck {
    pub(crate) gone: Arc<AtomicBool>,
    pub(crate) killed: Arc<AtomicBool>,
    pub(crate) looked_at: Arc<AtomicBool>,
}

impl Process for Stuck {
    fn kill(&mut self) {
        self.killed.store(true, SeqCst);
    }

    fn is_gone(&mut self) -> bool {
        self.looked_at.store(true, SeqCst);
        self.gone.load(SeqCst)
    }
}

#[tokio::test]
async fn a_killed_process_that_ends_is_gone() {
    let process = Stuck::default();
    process.gone.store(true, SeqCst);
    assert!(kill("ends", Box::new(process.clone()), LONG).await);
    assert!(process.killed.load(SeqCst));
    assert!(!may_still_run("ends"));
}

#[tokio::test]
async fn a_process_that_outlives_the_limit_is_remembered_until_it_is_gone() {
    let process = Stuck::default();
    assert!(!kill("outlives", Box::new(process.clone()), SHORT).await);
    assert!(may_still_run("outlives"));
    assert!(!may_still_run("another"), "only its own plugin");
    process.gone.store(true, SeqCst);
    assert!(!may_still_run("outlives"));
}

#[tokio::test]
async fn a_failed_start_says_when_its_process_may_still_run() {
    let failure = || PluginError::ConnectTimeout {
        plugin_id: "failed-start".to_owned(),
        port: 1,
    };
    let process = Stuck::default();
    let start = |limit| failed_start("failed-start", Box::new(process.clone()), limit, failure());
    let stuck = start(SHORT).await.to_string();
    assert!(stuck.contains("timed out waiting"), "{stuck}");
    assert!(stuck.contains("may still be running"), "{stuck}");
    process.gone.store(true, SeqCst);
    assert_eq!(start(LONG).await.to_string(), failure().to_string());
}
