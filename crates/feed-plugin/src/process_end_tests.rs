use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};

use super::{Process, may_still_run, remember};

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

    fn end(&mut self) -> Option<String> {
        self.looked_at.store(true, SeqCst);
        self.gone.load(SeqCst).then(|| "ended".to_owned())
    }
}

#[test]
fn a_process_is_remembered_until_the_last_of_its_plugin_is_gone() {
    let (first, second) = (Stuck::default(), Stuck::default());
    remember("two-processes", Box::new(first.clone()));
    remember("two-processes", Box::new(second.clone()));
    first.gone.store(true, SeqCst);
    assert!(may_still_run("two-processes"));
    assert!(!may_still_run("another"), "only its own plugin");
    second.gone.store(true, SeqCst);
    assert!(!may_still_run("two-processes"));
}
