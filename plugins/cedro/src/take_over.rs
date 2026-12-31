//! What the plugin keeps, and where. It lives in the data folder quantick names, so that
//! replacing the plugin folder with a new version loses nothing.
//!
//! What earlier versions kept beside the executable is brought over at each start:
//! hard-linked, or copied where a link cannot be made. Nothing is deleted or overwritten:
//! the old files stay, and a file that differs from the one already there is kept beside
//! it as `<name>.1`, `<name>.2` and so on.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use tracing::{info, warn};

/// The variable quantick names the plugin's data folder in; unset by older versions.
pub const DATA_DIR_ENV: &str = "QUANTICK_PLUGIN_DATA_DIR";

/// Where the day tapes are written, and where an earlier version wrote them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TapeDirs {
    pub dir: PathBuf,
    /// Still read, and brought into `dir` when the journal opens.
    pub old: Option<PathBuf>,
}

/// The data folder this run was given, when it was given one.
pub fn data_dir() -> Option<PathBuf> {
    std::env::var_os(DATA_DIR_ENV)
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
}

/// The folder of the running executable: the plugin folder.
pub fn program_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    exe.parent().map(Path::to_path_buf)
}

/// `CEDRO_TAPE_DIR` as given; else `tapes` in the data folder; else, with no usable data
/// folder, `tapes` beside the executable.
pub fn tape_dirs(
    named: Option<OsString>,
    data: Option<&Path>,
    program: Option<&Path>,
) -> Option<TapeDirs> {
    if let Some(dir) = named {
        return Some(TapeDirs {
            dir: PathBuf::from(dir),
            old: None,
        });
    }
    let beside = program.map(|dir| dir.join("tapes"));
    if let Some(data) = data {
        let dir = data.join("tapes");
        match fs::create_dir_all(&dir) {
            Ok(()) => return Some(TapeDirs { dir, old: beside }),
            Err(error) => {
                warn!(%error, "No tapes folder in the data folder; recording beside the program")
            }
        }
    }
    beside.map(|dir| TapeDirs { dir, old: None })
}

/// Bring every file under `old` to the same place under `new`. A file that cannot be
/// brought is left where it is, named in the log, and tried again at the next start.
pub fn bring_dir(old: &Path, new: &Path) {
    let mut left = 0_usize;
    walk(old, new, Path::new(""), &mut left);
    if left > 0 {
        warn!(
            files = left,
            "Some recordings could not be moved to the data folder; they are read where they are"
        );
    }
}

fn walk(old: &Path, new: &Path, under: &Path, left: &mut usize) {
    let entries = match fs::read_dir(old.join(under)) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return,
        Err(error) => {
            *left += 1;
            warn!(folder = %under.display(), %error, "Cannot list an old recordings folder");
            return;
        }
    };
    for entry in entries {
        let Ok(entry) = entry else {
            *left += 1;
            continue;
        };
        let under = under.join(entry.file_name());
        if old.join(&under).is_dir() {
            walk(old, new, &under, left);
        } else if let Err(error) = bring(&old.join(&under), &new.join(&under)) {
            *left += 1;
            warn!(file = %under.display(), %error, "Cannot move a recording to the data folder");
        }
    }
}

/// `file` and the copies kept beside it: `file.1`, `file.2`...
pub(crate) fn copies(file: &Path) -> Vec<PathBuf> {
    let mut all = vec![file.to_path_buf()];
    all.extend(
        (1..)
            .map(|n| numbered(file, n))
            .take_while(|path| path.exists()),
    );
    all
}

fn numbered(file: &Path, n: u32) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(format!(".{n}"));
    PathBuf::from(name)
}

fn free_number(file: &Path) -> PathBuf {
    let mut n = 1;
    while numbered(file, n).exists() {
        n += 1;
    }
    numbered(file, n)
}

/// Make sure `new`, or a copy beside it, holds everything `old` holds.
pub(crate) fn bring(old: &Path, new: &Path) -> io::Result<()> {
    if let Some(dir) = new.parent() {
        fs::create_dir_all(dir)?;
    }
    if !new.exists() {
        return put(old, new);
    }
    let held = copies(new);
    // A link, or a copy made here: not read again at every start.
    let stamp = |path: &Path| {
        let meta = fs::metadata(path).ok()?;
        Some((meta.len(), meta.modified().ok()?))
    };
    let this = stamp(old);
    if this.is_some() && held.iter().any(|copy| stamp(copy) == this) {
        return Ok(());
    }
    let wanted = fs::read(old)?;
    if (held.iter()).any(|copy| fs::read(copy).is_ok_and(|bytes| bytes.starts_with(&wanted))) {
        return Ok(());
    }
    put(old, &free_number(new))
}

/// `old`'s content at `to`, which does not exist: a second name for the same file, else a
/// copy that takes its name only once it is whole.
fn put(old: &Path, to: &Path) -> io::Result<()> {
    if fs::hard_link(old, to).is_ok() {
        return Ok(());
    }
    copy_whole(old, to)
}

fn copy_whole(old: &Path, to: &Path) -> io::Result<()> {
    let bytes = fs::read(old)?;
    let modified = fs::metadata(old)?.modified()?;
    let mut name = to.as_os_str().to_owned();
    name.push(format!(".partial-{}", std::process::id()));
    let partial = PathBuf::from(name);
    let mut file = File::create(&partial)?;
    file.write_all(&bytes)?;
    file.set_modified(modified)?;
    file.sync_all()?;
    drop(file);
    // A rename would replace a file made meanwhile.
    if to.exists() {
        return Err(io::Error::from(io::ErrorKind::AlreadyExists));
    }
    fs::rename(&partial, to)
}

/// The settings file to read. `--config` wins, as before; else the data folder's
/// `config.toml`. The plugin folder's `config.toml`, while there, is copied into the data
/// folder, and a different one already there is kept as `config.toml.<n>`.
pub fn config_file(
    named: Option<PathBuf>,
    data: Option<&Path>,
    program: Option<&Path>,
) -> Option<PathBuf> {
    let Some(data) = data else {
        return named;
    };
    let kept = data.join("config.toml");
    let beside = program.map(|dir| dir.join("config.toml"));
    if let Some(beside) = beside.filter(|path| path.is_file())
        && let Err(error) = keep_current(&beside, &kept)
    {
        warn!(%error, "Cannot copy config.toml to the data folder; it stays in the plugin folder");
    }
    named.or_else(|| kept.is_file().then_some(kept))
}

fn keep_current(beside: &Path, kept: &Path) -> io::Result<()> {
    if let Some(dir) = kept.parent() {
        fs::create_dir_all(dir)?;
    }
    if kept.is_file() {
        if fs::read(kept)? == fs::read(beside)? {
            return Ok(());
        }
        fs::rename(kept, free_number(kept))?;
        info!("The data folder's config.toml differed; kept under a number");
    }
    put(beside, kept)
}

#[cfg(test)]
#[path = "take_over_tests.rs"]
mod take_over_tests;
