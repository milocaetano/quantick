//! Validated, exclusive copy creation and atomic source replacement.
use super::{ScriptDocument, ScriptLibrary, ScriptLibraryPort, ScriptOrigin, is_pine};
use crate::StoreError;
use quantick_indicators::script_runtime::{NOT_JAVASCRIPT, SCRIPT_EXTENSION};
use std::{
    io::{Read, Write},
    path::Path,
};

use super::MAX_SOURCE_BYTES;

pub(super) fn read_source(path: &Path) -> Result<String, StoreError> {
    // The name alone: the refusal reaches agents, and a folder can hold the
    // person's name.
    let failed = |error| {
        let name = path.file_name().unwrap_or_default().display();
        StoreError::io(format!("cannot read {name}"), error)
    };
    let file = std::fs::File::open(path).map_err(failed)?;
    let mut bytes = Vec::new();
    file.take((MAX_SOURCE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(failed)?;
    if bytes.len() > MAX_SOURCE_BYTES {
        return Err(StoreError::invalid("source exceeds 256 KiB"));
    }
    String::from_utf8(bytes)
        .map_err(|e| StoreError::Parse(format!("script source is not UTF-8: {e}")))
}

/// A library name: letters, digits, underscores or hyphens, then the
/// lowercase [`SCRIPT_EXTENSION`].
pub(super) fn validate_id(id: &str) -> Result<(), StoreError> {
    if is_pine(id) {
        return Err(StoreError::invalid(NOT_JAVASCRIPT));
    }
    let stem = (id.strip_suffix(SCRIPT_EXTENSION)).and_then(|stem| stem.strip_suffix('.'));
    let valid = |stem: &str| {
        !stem.is_empty()
            && id.len() <= 128
            && (stem.bytes()).all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    };
    if !stem.is_some_and(valid) {
        return Err(StoreError::invalid(format!(
            "use letters, digits, underscores or hyphens followed by .{SCRIPT_EXTENSION}"
        )));
    }
    Ok(())
}

fn write_source(path: &Path, source: &str, exclusive: bool) -> Result<(), StoreError> {
    if source.len() > MAX_SOURCE_BYTES {
        return Err(StoreError::invalid("source exceeds 256 KiB"));
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true);
    if exclusive {
        options.create_new(true);
    } else {
        options.truncate(true);
    }
    let mut file = options
        .open(path)
        .map_err(|e| StoreError::io("cannot write script", e))?;
    let result = file
        .write_all(source.as_bytes())
        .and_then(|()| file.sync_all())
        .map_err(|e| StoreError::io("cannot persist script", e));
    drop(file);
    if result.is_err() && exclusive {
        let _ = std::fs::remove_file(path);
    }
    result
}

impl ScriptLibrary {
    pub(super) fn copy_document(
        &mut self,
        id: &str,
        new_id: &str,
    ) -> Result<ScriptDocument, StoreError> {
        let original = ScriptLibraryPort::read(self, id)?;
        self.create_document(new_id, &original.source)
    }

    /// Write `source` as the new library file `new_id`, never over one.
    pub(super) fn create_document(
        &mut self,
        new_id: &str,
        source: &str,
    ) -> Result<ScriptDocument, StoreError> {
        if self
            .entries
            .iter()
            .any(|e| e.name.eq_ignore_ascii_case(new_id))
        {
            return Err(StoreError::invalid(
                "a script with that name already exists",
            ));
        }
        self.create_source(new_id, source)
    }

    /// Write `source` as library file `id`: a new file, or with `replace`
    /// over one of the folder's own, never over a built-in.
    ///
    /// # Errors
    ///
    /// A bad name, a name taken without `replace`, a built-in, or a failed
    /// write.
    pub fn write(
        &mut self,
        id: &str,
        source: &str,
        replace: bool,
    ) -> Result<ScriptDocument, StoreError> {
        // Only a new file's name is checked: replacing keeps the folder's own.
        if !(replace && self.index_of(id).is_some()) {
            validate_id(id)?;
            return self.create_document(id, source);
        }
        let document = ScriptDocument {
            id: id.to_owned(),
            title: super::script_title(id),
            source: source.to_owned(),
            read_only: false,
        };
        self.save_document(&document)?;
        Ok(document)
    }

    pub(super) fn save_document(&mut self, document: &ScriptDocument) -> Result<(), StoreError> {
        let entry = self
            .entries
            .iter()
            .find(|e| e.name == document.id)
            .ok_or_else(|| {
                StoreError::invalid(if is_pine(&document.id) {
                    NOT_JAVASCRIPT
                } else {
                    "unknown script"
                })
            })?;
        let ScriptOrigin::File(path) = &entry.origin else {
            return Err(StoreError::invalid(
                "built-in and plugin scripts are read-only; create an editable copy",
            ));
        };
        if document.read_only
            || path.parent() != Some(self.directory.as_path())
            || std::fs::symlink_metadata(path)
                .map_err(StoreError::Io)?
                .file_type()
                .is_symlink()
        {
            return Err(StoreError::invalid(
                "script is not an editable library file",
            ));
        }
        // The temporary file is exclusive: never follow an existing link or overwrite a
        // concurrent writer's temporary data. Rename leaves the old source on failure.
        let temporary = path.with_added_extension("saving");
        write_source(&temporary, &document.source, true)?;
        let result = std::fs::rename(&temporary, path)
            .map_err(|e| StoreError::io("cannot replace script", e));
        if result.is_err() {
            let _ = std::fs::remove_file(&temporary);
        }
        result
    }
}

#[cfg(test)]
#[path = "persistence_tests.rs"]
mod persistence_tests;
