use super::{
    MAX_SOURCE_BYTES, ScriptDocument, ScriptEntry, ScriptLibrary, ScriptOrigin, script_title,
};
use crate::StoreError;
use std::io::Write;

impl ScriptLibrary {
    /// Publish a complete new file without replacing another writer's source.
    pub fn create_source(&mut self, id: &str, source: &str) -> Result<ScriptDocument, StoreError> {
        let stem = id
            .strip_suffix(".pine")
            .ok_or_else(|| StoreError::invalid("Use a .pine file name"))?;
        if stem.is_empty()
            || id.len() > 128
            || !stem
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err(StoreError::invalid(
                "Use letters, digits, underscores or hyphens followed by .pine",
            ));
        }
        if source.len() > MAX_SOURCE_BYTES {
            return Err(StoreError::invalid("Source exceeds 256 KiB"));
        }
        std::fs::create_dir_all(&self.directory).map_err(StoreError::Io)?;
        let path = self.directory.join(id);
        let staging = self
            .directory
            .join(id.to_ascii_lowercase())
            .with_extension("pine.creating");
        let mut file = std::fs::File::create_new(&staging)
            .map_err(|e| StoreError::io("Cannot reserve strategy name", e))?;
        let written = (|| -> std::io::Result<()> {
            let collision = || {
                std::io::Error::new(
                    std::io::ErrorKind::AlreadyExists,
                    "A script with that name already exists",
                )
            };
            if super::EMBEDDED_SCRIPTS
                .iter()
                .any(|(name, _)| name.eq_ignore_ascii_case(id))
            {
                return Err(collision());
            }
            for entry in std::fs::read_dir(&self.directory)? {
                if entry?.file_name().eq_ignore_ascii_case(id) {
                    return Err(collision());
                }
            }
            file.write_all(source.as_bytes())?;
            file.sync_all()
        })();
        drop(file);
        let published = written.and_then(|()| std::fs::hard_link(&staging, &path));
        let _ = std::fs::remove_file(staging);
        published.map_err(|e| StoreError::io("Cannot create strategy", e))?;
        self.entries.push(ScriptEntry {
            name: id.into(),
            origin: ScriptOrigin::File(path),
        });
        Ok(ScriptDocument {
            id: id.into(),
            title: script_title(id),
            source: source.into(),
            read_only: false,
        })
    }
}

#[cfg(test)]
#[path = "create_source_tests.rs"]
mod create_source_tests;
