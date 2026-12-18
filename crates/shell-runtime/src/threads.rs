//! One-shot OS threads the window starts for work it must not wait on.
//!
//! The long-lived workers run on `quantick_feed::worker_threads::OsThreads`
//! behind the backpressure port. A job that answers once through a channel
//! the window polls each frame starts here, so `ui-egui` never spawns a
//! thread itself.

/// Start `work` on a new OS thread called `name`, detached: nothing joins it,
/// and it ends when `work` returns. An error is the OS refusing the thread.
///
/// # Errors
/// The OS refused to start the thread.
pub fn spawn_detached(name: &str, work: impl FnOnce() + Send + 'static) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(work)
        .map(drop)
}

#[cfg(test)]
#[path = "threads_tests.rs"]
mod threads_tests;
