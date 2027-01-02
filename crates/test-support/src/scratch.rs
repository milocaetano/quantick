//! Scratch directories the tests own, rather than leak.
//!
//! The workspace's one copy. A crate whose tests touch a real disk names this
//! crate in `[dev-dependencies]` and declares its module with
//! [`scratch!`](crate::scratch!):
//!
//! ```ignore
//! #[cfg(test)]
//! mod scratch {
//!     quantick_test_support::scratch!();
//! }
//! ```
//!
//! and reaches `crate::scratch::ScratchDir` and the rest from there. A dev
//! edge never reaches a release binary, so sharing the code costs the shipped
//! build nothing. Only `crates/guards/src/scratch_dir.rs` keeps its own, since
//! `guards` depends on nothing. The repository guard
//! `crates/guards/src/scratch.rs` names these files and refuses
//! `std::env::temp_dir()` anywhere else.
//!
//! **Unique per run.** Every path carries [`run_token`] — the process id *and*
//! the nanoseconds since the epoch at which this process first asked. Windows
//! reuses a process id within minutes, so a folder named after the id alone is
//! a folder a later run inherits populated, and the failure looks like the
//! change under test. A reused pid cannot reproduce the nanosecond.
//!
//! **Removed by an owner.** A test that can hold a value holds a
//! [`ScratchDir`] or [`ScratchFile`], which removes its tree on `Drop` —
//! including on a panic, which unwinds. A path a test build injects into
//! production code (`ui-egui`'s `store_home::SCRATCH`) has no such value: it is
//! re-resolved on every call and must answer the same twice. Those take
//! [`thread_dir`], which hands the directory to the test's own thread and
//! removes it when that thread ends. `libtest` runs each test on a thread it
//! spawned, whose thread-locals drop on the way out; under `--test-threads=1`
//! the main thread runs them and the process exits without that, leaving one
//! directory per label behind.
//!
//! **Its parent is its own too.** The directory handed out sits one level
//! inside the one that is removed, so what the code under test derives beside
//! it (the broker journal beside the trades folder) is never shared through
//! the temp folder and goes with it.
//!
//! **Named for its crate.** Every folder opens with the declaring crate's
//! package name, so one `ls` finds a crate's leftovers. The macro expands
//! `env!("CARGO_PKG_NAME")` inside that crate and carries it here as a
//! [`Package`] type, so the names a crate reaches are this module's, fixed to
//! its own package.

use std::cell::RefCell;
use std::fs;
use std::marker::PhantomData;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

/// The crate a scratch path is named for. [`scratch!`](crate::scratch!)
/// implements it inside the declaring crate, where `CARGO_PKG_NAME` is that
/// crate's own.
pub trait Package {
    /// The prefix every scratch path carries: the declaring package's name.
    const NAME: &'static str;
}

/// Declares, in the module it expands in, the scratch helpers named for the
/// crate being compiled: `ScratchDir`, `ScratchFile`, `thread_dir` and
/// `run_token`, used exactly as this module's own.
#[macro_export]
macro_rules! scratch {
    () => {
        // Each declaring crate uses its own subset of these.
        #[allow(unused_imports)]
        pub use $crate::scratch::run_token;

        /// The crate being compiled, which every scratch path opens with.
        pub enum ThisPackage {}

        impl $crate::scratch::Package for ThisPackage {
            const NAME: &'static str = env!("CARGO_PKG_NAME");
        }

        /// A directory of this test's own, removed when dropped.
        #[allow(dead_code)]
        pub type ScratchDir = $crate::scratch::ScratchDir<ThisPackage>;

        /// One scratch file in a directory of its own.
        #[allow(dead_code)]
        pub type ScratchFile = $crate::scratch::ScratchFile<ThisPackage>;

        /// A directory this thread shares per label, removed with the thread.
        #[allow(dead_code)]
        pub fn thread_dir(label: &str) -> ::std::path::PathBuf {
            $crate::scratch::thread_dir::<ThisPackage>(label)
        }
    };
}

/// A token no other run of this crate can produce: this process's id, and the
/// nanoseconds since the epoch at which it first asked.
///
/// Read **once** per process, not once per call: a per-call read would make
/// two resolutions of the same stable [`thread_dir`] path disagree.
pub fn run_token() -> &'static str {
    static TOKEN: OnceLock<String> = OnceLock::new();
    TOKEN.get_or_init(|| {
        // A clock that refuses to answer is not a reason to fail a test run;
        // the pid alone still separates concurrent runs.
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        format!("{}-{nanos}", std::process::id())
    })
}

/// A directory tree removed with everything under it when the value drops:
/// the one owner of removal, which [`thread_dir`]'s thread-local can hold
/// without naming a [`Package`].
struct Owned {
    /// What is removed: the directory handed out and whatever sits beside it.
    root: PathBuf,
    dir: PathBuf,
}

impl Owned {
    /// A fresh directory `<package>-<pid>-<nanos>-<counter>-<label>/d`,
    /// created so a caller can write into it at once.
    fn new(package: &str, label: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "{package}-{}-{}-{label}",
            run_token(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let dir = root.join("d");
        fs::create_dir_all(&dir).expect("a scratch directory is creatable");
        Self { root, dir }
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        // Best-effort: a file something the test spawned still holds open is
        // not worth failing a green test over, and the run token means no
        // later run can inherit it.
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// A directory of this test's own, removed with everything under it when the
/// value is dropped.
///
/// Keep it alive for as long as the files matter: a `ScratchDir` dropped at
/// the end of the statement that created it takes its files with it.
pub struct ScratchDir<P: Package> {
    dir: Owned,
    package: PhantomData<P>,
}

impl<P: Package> ScratchDir<P> {
    /// A fresh directory `<package>-<pid>-<nanos>-<counter>-<label>/d`,
    /// created so a caller can write into it at once.
    pub fn new(label: &str) -> Self {
        Self {
            dir: Owned::new(P::NAME, label),
            package: PhantomData,
        }
    }

    /// The directory itself.
    pub fn path(&self) -> &Path {
        &self.dir.dir
    }

    /// A path inside it. The file need not exist — a test asking what happens
    /// to a missing file wants exactly this.
    pub fn join(&self, relative: impl AsRef<Path>) -> PathBuf {
        self.dir.dir.join(relative)
    }

    /// Write `contents` at `relative`, creating parent folders as needed.
    pub fn write(&self, relative: impl AsRef<Path>, contents: &str) -> PathBuf {
        let path = self.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("a scratch parent is creatable");
        }
        fs::write(&path, contents).expect("a scratch file is writable");
        path
    }
}

impl<P: Package> std::ops::Deref for ScratchDir<P> {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.dir.dir
    }
}

impl<P: Package> AsRef<Path> for ScratchDir<P> {
    fn as_ref(&self) -> &Path {
        &self.dir.dir
    }
}

/// One scratch *file*, in a directory of its own that removes itself. It
/// stands where a `&Path` naming a file is wanted.
pub struct ScratchFile<P: Package> {
    /// Held only for its `Drop`: removing the directory removes the file.
    _dir: ScratchDir<P>,
    path: PathBuf,
}

impl<P: Package> ScratchFile<P> {
    /// `name` inside a fresh directory labelled `label`.
    pub fn new(label: &str, name: &str) -> Self {
        let dir = ScratchDir::new(label);
        let path = dir.join(name);
        Self { _dir: dir, path }
    }

    /// The file's path. It does not exist until something writes it.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl<P: Package> std::ops::Deref for ScratchFile<P> {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.path
    }
}

impl<P: Package> AsRef<Path> for ScratchFile<P> {
    fn as_ref(&self) -> &Path {
        &self.path
    }
}

/// This thread's shared directories: package, label and the owner of each.
type ThreadDirs = Vec<(&'static str, String, Owned)>;

thread_local! {
    /// The per-thread directories this thread's tests share, removed with
    /// the thread.
    static OWNED: RefCell<ThreadDirs> = const { RefCell::new(Vec::new()) };
}

/// A directory shared by every call on this thread with the same `label`,
/// created on first use and removed when the thread ends.
///
/// Stable per (run, thread, label), and only that: a *different* thread gets
/// a different directory, which keeps two tests apart. So never hand a
/// `thread_dir` path to anything that outlives the test's thread, and never
/// expect a spawned thread to resolve the same path — a test that needs one
/// directory across threads wants a [`ScratchDir`] it passes by path.
pub fn thread_dir<P: Package>(label: &str) -> PathBuf {
    OWNED.with(|owned| {
        let mut dirs = owned.borrow_mut();
        let known = dirs
            .iter()
            .find(|(package, known, _)| *package == P::NAME && known == label);
        if let Some((_, _, dir)) = known {
            // Re-created if a test removed it, so a later caller on this
            // thread still gets a directory that exists.
            let _ = fs::create_dir_all(&dir.dir);
            return dir.dir.clone();
        }
        let dir = Owned::new(P::NAME, label);
        let path = dir.dir.clone();
        dirs.push((P::NAME, label.to_owned(), dir));
        path
    })
}

#[cfg(test)]
#[path = "scratch_tests.rs"]
mod tests;
