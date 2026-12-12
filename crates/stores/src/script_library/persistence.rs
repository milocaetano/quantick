//! Validated, exclusive copy creation and atomic source replacement.
use super::{ScriptDocument, ScriptEntry, ScriptLibrary, ScriptLibraryPort, ScriptOrigin};
use crate::StoreError;
use std::{
    io::{Read, Write},
    path::Path,
};

use super::MAX_SOURCE_BYTES;

pub(super) fn read_source(path: &Path) -> Result<String, StoreError> {
    let file = std::fs::File::open(path)
        .map_err(|e| StoreError::io(format!("cannot read {}", path.display()), e))?;
    let mut bytes = Vec::new();
    file.take((MAX_SOURCE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|e| StoreError::io(format!("cannot read {}", path.display()), e))?;
    if bytes.len() > MAX_SOURCE_BYTES {
        return Err(StoreError::invalid("source exceeds 256 KiB"));
    }
    String::from_utf8(bytes)
        .map_err(|e| StoreError::Parse(format!("script source is not UTF-8: {e}")))
}

fn validate_id(id: &str) -> Result<(), StoreError> {
    let stem = id
        .strip_suffix(".pine")
        .ok_or_else(|| StoreError::invalid("script name must end in .pine"))?;
    if stem.is_empty()
        || id.len() > 128
        || !stem
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err(StoreError::invalid(
            "use letters, digits, underscores or hyphens followed by .pine",
        ));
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
        validate_id(new_id)?;
        if self
            .entries
            .iter()
            .any(|e| e.name.eq_ignore_ascii_case(new_id))
        {
            return Err(StoreError::invalid(
                "a script with that name already exists",
            ));
        }
        std::fs::create_dir_all(&self.directory).map_err(StoreError::Io)?;
        let path = self.directory.join(new_id);
        write_source(&path, source, true)?;
        self.entries.push(ScriptEntry {
            name: new_id.into(),
            origin: ScriptOrigin::File(path),
        });
        ScriptLibraryPort::read(self, new_id)
    }

    pub(super) fn save_document(&mut self, document: &ScriptDocument) -> Result<(), StoreError> {
        let entry = self
            .entries
            .iter()
            .find(|e| e.name == document.id)
            .ok_or_else(|| StoreError::invalid("unknown script"))?;
        let ScriptOrigin::File(path) = &entry.origin else {
            return Err(StoreError::invalid(
                "built-in scripts are read-only; create an editable copy",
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
        let temporary = path.with_extension("pine.saving");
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
mod tests {
    use super::*;
    #[test]
    fn script_copy_preserves_builtin() {
        let directory = crate::scratch::ScratchDir::new("copy");
        let mut library = ScriptLibrary::open(&directory);
        let original = ScriptLibraryPort::read(&library, "rsi.pine").unwrap();
        assert!(library.save(&original).is_err());
        let mut copy = library.copy("rsi.pine", "my-rsi.pine").unwrap();
        assert!(!copy.read_only);
        assert_ne!(copy.id, original.id);
        copy.source = "plot(close)".into();
        library.save(&copy).unwrap();
        assert_eq!(
            ScriptLibraryPort::read(&library, "rsi.pine").unwrap(),
            original
        );
        let reopened = ScriptLibrary::open(&directory);
        assert_eq!(ScriptLibraryPort::read(&reopened, &copy.id).unwrap(), copy);
        for invalid in [
            "my-rsi.pine",
            "MY-RSI.pine",
            "../escape.pine",
            "C:/escape.pine",
            "bad.pine/next.pine",
        ] {
            assert!(library.copy("rsi.pine", invalid).is_err(), "{invalid}");
        }
        std::fs::write(directory.join("limit.pine"), vec![b'x'; MAX_SOURCE_BYTES]).unwrap();
        let exact = ScriptLibrary::open(&directory);
        assert_eq!(
            ScriptLibraryPort::read(&exact, "limit.pine")
                .unwrap()
                .source
                .len(),
            MAX_SOURCE_BYTES
        );
        std::fs::write(
            directory.join("large.pine"),
            vec![b'x'; MAX_SOURCE_BYTES + 1],
        )
        .unwrap();
        let mut reopened = ScriptLibrary::open(&directory);
        assert!(
            ScriptLibraryPort::read(&reopened, "large.pine")
                .unwrap_err()
                .to_string()
                .contains("256 KiB")
        );
        assert!(reopened.copy("large.pine", "large-copy.pine").is_err());
        assert!(!directory.join("large-copy.pine").exists());
    }
}
