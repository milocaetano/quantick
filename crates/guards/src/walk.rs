//! The one walk of the tree every guard lists its files with.
//!
//! A guard passes the folders it enters and the files it keeps, and gets both
//! halves of the answer: the files, sorted, and everything the walk could not
//! look at. A guard that drops the second half reports a clean tree over files
//! nobody opened, so each [`Missed`] becomes a finding or a refused
//! measurement, never silence.

use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::io;
use std::path::Path;

use crate::Finding;

/// What the guards ask for when a path could not be looked at.
pub(crate) const UNREAD_REMEDY: &str = "A path this guard scans could not be listed or read, so it \
    was not checked. Fix the path the finding names. Until then the guard is not reporting a \
    clean tree; it is reporting that it could not look.";

/// What a walk does with a symbolic link or a junction.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Links {
    /// Treat it as the file or folder it points at.
    Follow,
    /// Leave it out: what it points at is not this tree's.
    Skip,
    /// Miss it: the guard cannot vouch for a source reached twice.
    Refuse,
}

/// A path the walk, or the guard reading what it found, could not look at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Missed {
    /// Workspace-relative, a folder with its trailing slash.
    pub(crate) path: String,
    pub(crate) reason: String,
}

impl Missed {
    /// A file the walk found and the guard could not read.
    pub(crate) fn unread(path: &str, error: &io::Error) -> Self {
        Self {
            path: path.to_owned(),
            reason: format!("could not be read: {error}"),
        }
    }

    /// The line a refused measurement names this path with.
    pub(crate) fn line(&self) -> String {
        format!("  {self}")
    }

    pub(crate) fn finding(&self) -> Finding {
        Finding::new(self.to_string(), UNREAD_REMEDY)
    }
}

impl fmt::Display for Missed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.path, self.reason)
    }
}

/// What a walk found, and what it could not look at.
#[derive(Default)]
pub(crate) struct Listing {
    /// Workspace-relative paths with forward slashes, sorted.
    pub(crate) files: Vec<String>,
    /// In the order the walk met them.
    pub(crate) missed: Vec<Missed>,
}

/// Every file under `dir` that `keep` accepts, through every folder `enter`
/// accepts. Both are asked with a workspace-relative path.
pub(crate) fn files(
    root: &Path,
    dir: &str,
    links: Links,
    enter: &dyn Fn(&str) -> bool,
    keep: &dyn Fn(&str) -> bool,
) -> Listing {
    let mut listing = Listing::default();
    let wanted = |path: &str| enter(path) || keep(path);
    let read = |dir: &str| read_folder(root, dir, links, &wanted);
    descend(&read, dir, links, enter, keep, &mut listing);
    listing.files.sort();
    listing
}

/// The folders directly inside `dir`, sorted; its files are left out.
pub(crate) fn folders(root: &Path, dir: &str) -> (Vec<String>, Vec<Missed>) {
    let mut missed = Vec::new();
    let read = |dir: &str| read_folder(root, dir, Links::Follow, &|_| true);
    let folders = level(&read, dir, Links::Follow, &mut missed)
        .into_iter()
        .filter_map(|(path, folder)| folder.then_some(path))
        .collect();
    (folders, missed)
}

/// Whether nothing is at `relative`: a deleted file holds nothing to check. A
/// dangling link is still there, and still unread.
pub(crate) fn absent(root: &Path, relative: &str) -> bool {
    fs::symlink_metadata(root.join(relative))
        .is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
}

/// Every folder but build output, which is no one's writing.
pub(crate) fn outside_target(dir: &str) -> bool {
    name(dir) != "target"
}

/// Every folder but build output and `tests/`.
pub(crate) fn outside_tests(dir: &str) -> bool {
    outside_target(dir) && name(dir) != "tests"
}

/// The last segment of a workspace-relative path.
fn name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

enum Kind {
    Folder,
    File,
    Link,
}

/// One folder's entries, or why it has none; an entry fails on its own.
type Entries = io::Result<Vec<io::Result<(OsString, Kind)>>>;

/// A link under a name nobody `wanted` stays a link: where it leads is not asked.
fn read_folder(root: &Path, dir: &str, links: Links, wanted: &dyn Fn(&str) -> bool) -> Entries {
    let kind = |entry: &fs::DirEntry| {
        let mut kind = entry.file_type()?;
        if kind.is_symlink() {
            let path = format!("{dir}/{}", entry.file_name().display());
            if links != Links::Follow || !wanted(&path) {
                return Ok(Kind::Link);
            }
            kind = fs::metadata(entry.path())?.file_type();
        }
        Ok(if kind.is_dir() {
            Kind::Folder
        } else {
            Kind::File
        })
    };
    Ok(fs::read_dir(root.join(dir))?
        .map(|entry| {
            let entry = entry?;
            let named = |error: io::Error| {
                let name = entry.file_name();
                io::Error::new(error.kind(), format!("{}: {error}", name.display()))
            };
            let kind = kind(&entry).map_err(named)?;
            Ok((entry.file_name(), kind))
        })
        .collect())
}

fn descend(
    read: &dyn Fn(&str) -> Entries,
    dir: &str,
    links: Links,
    enter: &dyn Fn(&str) -> bool,
    keep: &dyn Fn(&str) -> bool,
    listing: &mut Listing,
) {
    for (path, folder) in level(read, dir, links, &mut listing.missed) {
        if folder {
            if enter(&path) {
                descend(read, &path, links, enter, keep, listing);
            }
        } else if keep(&path) {
            listing.files.push(path);
        }
    }
}

/// The paths directly inside `dir`, sorted, each with whether it is a folder.
fn level(
    read: &dyn Fn(&str) -> Entries,
    dir: &str,
    links: Links,
    missed: &mut Vec<Missed>,
) -> Vec<(String, bool)> {
    let mut miss = |path: String, reason: String| missed.push(Missed { path, reason });
    let entries = match read(dir) {
        Ok(entries) => entries,
        Err(error) => {
            miss(
                format!("{dir}/"),
                format!("directory could not be listed: {error}"),
            );
            return Vec::new();
        }
    };
    let mut found = Vec::new();
    for entry in entries {
        let (name, kind) = match entry {
            Ok(entry) => entry,
            Err(error) => {
                miss(
                    format!("{dir}/"),
                    format!("an entry could not be read: {error}"),
                );
                continue;
            }
        };
        let path = format!("{dir}/{}", name.display());
        if name.to_str().is_none() {
            // The path would name some other file, so nothing could read it.
            miss(path, "an entry's name is not UTF-8".to_owned());
            continue;
        }
        match kind {
            Kind::Folder => found.push((path, true)),
            Kind::File => found.push((path, false)),
            Kind::Link if links == Links::Refuse => {
                miss(path, "unsupported source symlink".to_owned());
            }
            Kind::Link => {}
        }
    }
    found.sort();
    found
}

#[cfg(test)]
#[path = "walk_tests.rs"]
mod walk_tests;
