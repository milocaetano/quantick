//! A merge base from before `crates/app` became `crates/ui-egui`.
//!
//! The delta ratchets read the head and its merge base with one set of names:
//! the directory they measure and the keys their baselines record both spell
//! the shell crate. A base older than the rename spells it `crates/app`, so
//! every one of them would call the base unmeasurable and its signed
//! fragments edited, though a rename moves no line and signs no growth.
//!
//! Such a base is read through a copy that spells today's names: its `crates/`
//! tree with the shell's directory renamed, and the guards' own `.txt` files
//! (baselines, fragments, allowlists) rewritten the way the rename rewrote
//! them. Source files are copied as they are: the base's code is what is being
//! measured. Any other base is read in place.
//!
//! Remove this module once no open branch's merge base predates the rename.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use crate::error::GuardError;

/// The shell crate's directory before the rename, and after it.
const FORMER: &str = "crates/app";
const CURRENT: &str = "crates/ui-egui";

/// The struct-width key prefix before the rename, and after it.
const FORMER_KEY: &str = "app::";
const CURRENT_KEY: &str = "ui-egui::";

/// The file that marks a directory as a view this module built, so a rebuild
/// only ever removes what it made.
const MARKER: &str = ".quantick-guards-renamed-base";

/// The root to read `base` through: `base` itself, or a renamed copy of it.
///
/// Each base is copied once per process, beside it, and rebuilt fresh on the
/// next run.
pub fn view(base: &Path) -> Result<PathBuf, GuardError> {
    if !base.join(FORMER).join("Cargo.toml").is_file() || base.join(CURRENT).exists() {
        return Ok(base.to_path_buf());
    }
    static BUILT: OnceLock<Mutex<BTreeMap<PathBuf, PathBuf>>> = OnceLock::new();
    let mut built = BUILT
        .get_or_init(Mutex::default)
        .lock()
        .map_err(|_| GuardError::located("renamed base", "a previous build panicked"))?;
    if let Some(view) = built.get(base) {
        return Ok(view.clone());
    }
    let name = base.file_name().ok_or_else(|| {
        GuardError::located("renamed base", format!("{} has no name", base.display()))
    })?;
    let view = base.with_file_name(format!("{}-renamed", name.to_string_lossy()));
    if view.exists() {
        if !view.join(MARKER).is_file() {
            return Err(GuardError::located(
                "renamed base",
                format!(
                    "{} exists and is not a view this guard built",
                    view.display()
                ),
            ));
        }
        fs::remove_dir_all(&view).map_err(|error| GuardError::io(view.display(), error))?;
    }
    fs::create_dir_all(&view).map_err(|error| GuardError::io(view.display(), error))?;
    fs::write(view.join(MARKER), "").map_err(|error| GuardError::io(view.display(), error))?;
    copy(&base.join("crates"), &view.join("crates"), "crates")?;
    built.insert(base.to_path_buf(), view.clone());
    Ok(view)
}

/// Copy the tree at `from` to `to`, `relative` being `from`'s path from the
/// base root, renaming the shell's directory and rewriting the guards' text.
fn copy(from: &Path, to: &Path, relative: &str) -> Result<(), GuardError> {
    let entries = fs::read_dir(from).map_err(|error| GuardError::io(from.display(), error))?;
    fs::create_dir_all(to).map_err(|error| GuardError::io(to.display(), error))?;
    for entry in entries {
        let entry = entry.map_err(|error| GuardError::io(from.display(), error))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let source = format!("{relative}/{name}");
        let path = entry.path();
        if path.is_dir() {
            if name == "target" {
                continue;
            }
            let renamed = if source == FORMER {
                CURRENT
            } else {
                source.as_str()
            };
            let target_name = renamed.rsplit('/').next().unwrap_or(&name);
            copy(&path, &to.join(target_name), &source)?;
        } else if source.starts_with("crates/guards/") && name.ends_with(".txt") {
            let text = fs::read_to_string(&path).map_err(|error| GuardError::io(&source, error))?;
            fs::write(to.join(&name), rewrite(&text))
                .map_err(|error| GuardError::io(&source, error))?;
        } else {
            fs::copy(&path, to.join(&name)).map_err(|error| GuardError::io(&source, error))?;
        }
    }
    Ok(())
}

/// A guards text file as the rename left it: `crates/app` where it is the
/// whole directory name, and `app::` where it opens a line.
fn rewrite(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(FORMER) {
        let after = &rest[at + FORMER.len()..];
        let whole = !after
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-');
        out.push_str(&rest[..at]);
        out.push_str(if whole { CURRENT } else { FORMER });
        rest = after;
    }
    out.push_str(rest);
    out.split_inclusive('\n')
        .map(|line| match line.strip_prefix(FORMER_KEY) {
            Some(tail) => format!("{CURRENT_KEY}{tail}"),
            None => line.to_owned(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scratch_dir::ScratchDir;

    #[test]
    fn rewrite_renames_the_directory_and_the_struct_keys_only() {
        assert_eq!(
            rewrite("crates/app 10\r\ncrates/appearance 3\napp::Tab 23\n# app::Tab\n"),
            "crates/ui-egui 10\r\ncrates/appearance 3\nui-egui::Tab 23\n# app::Tab\n"
        );
        assert_eq!(
            rewrite("crates/app/src/a.rs x"),
            "crates/ui-egui/src/a.rs x"
        );
        assert_eq!(rewrite("crates/app-core 1"), "crates/app-core 1");
    }

    #[test]
    fn a_base_after_the_rename_is_read_in_place() {
        let root = ScratchDir::new("renamed-current");
        fs::create_dir_all(root.join("crates/ui-egui")).unwrap();
        fs::write(root.join("crates/ui-egui/Cargo.toml"), "").unwrap();
        assert_eq!(view(root.path()).unwrap(), root.path());
    }

    #[test]
    fn a_base_before_the_rename_is_read_through_a_renamed_copy() {
        let root = ScratchDir::new("renamed-former");
        let base = root.join("base");
        fs::create_dir_all(base.join("crates/app/src")).unwrap();
        fs::create_dir_all(base.join("crates/app/target")).unwrap();
        fs::create_dir_all(base.join("crates/guards/raises.d")).unwrap();
        fs::write(base.join("crates/app/Cargo.toml"), "[package]\n").unwrap();
        fs::write(base.join("crates/app/src/main.rs"), "// crates/app\n").unwrap();
        fs::write(base.join("crates/guards/raises.d/a.txt"), "crates/app +1\n").unwrap();

        let view = view(&base).unwrap();

        assert_eq!(view, root.join("base-renamed"));
        assert!(view.join(MARKER).is_file());
        assert!(!view.join("crates/app").exists());
        assert!(!view.join("crates/ui-egui/target").exists());
        let read = |path: &str| fs::read_to_string(view.join(path)).unwrap();
        assert_eq!(read("crates/ui-egui/src/main.rs"), "// crates/app\n");
        assert_eq!(read("crates/guards/raises.d/a.txt"), "crates/ui-egui +1\n");
    }

    #[test]
    fn a_directory_this_module_did_not_build_is_never_removed() {
        let root = ScratchDir::new("renamed-foreign");
        let base = root.join("base");
        fs::create_dir_all(base.join("crates/app")).unwrap();
        fs::write(base.join("crates/app/Cargo.toml"), "").unwrap();
        fs::create_dir_all(root.join("base-renamed")).unwrap();
        fs::write(root.join("base-renamed/keep.txt"), "").unwrap();

        assert!(view(&base).is_err());
        assert!(root.join("base-renamed/keep.txt").is_file());
    }
}
