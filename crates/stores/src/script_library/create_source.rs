use super::{
    MAX_SOURCE_BYTES, ScriptDocument, ScriptEntry, ScriptLibrary, ScriptOrigin, script_title,
};
use crate::StoreError;
use std::{io::Write, path::Path};

impl ScriptLibrary {
    /// Publish a complete new `.js` file without replacing another
    /// writer's source.
    pub fn create_source(&mut self, id: &str, source: &str) -> Result<ScriptDocument, StoreError> {
        super::persistence::validate_id(id)?;
        if source.len() > MAX_SOURCE_BYTES {
            return Err(StoreError::invalid("Source exceeds 256 KiB"));
        }
        std::fs::create_dir_all(&self.directory).map_err(StoreError::Io)?;
        let path = self.directory.join(id);
        let staging = (self.directory).join(format!("{}.creating", id.to_ascii_lowercase()));
        let mut file = std::fs::File::create_new(&staging)
            .map_err(|e| StoreError::io("Cannot reserve strategy name", e))?;
        let written = (|| -> std::io::Result<()> {
            let collision = || {
                std::io::Error::new(
                    std::io::ErrorKind::AlreadyExists,
                    "A script with that name already exists",
                )
            };
            if (super::EMBEDDED_SCRIPTS.iter())
                .map(|(name, _)| *name)
                .any(|name| name.eq_ignore_ascii_case(id))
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
        let published = written.and_then(|()| publish(&staging, &path));
        if published.is_err() {
            let _ = std::fs::remove_file(staging);
        }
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

/// Move the synced `staging` to the new name `path`, reserved first so a
/// script that appeared meanwhile is refused, never replaced. Not a hard link:
/// once its other name is deleted, Windows Defender can hold the new script
/// for seconds, and its first save fails with "access denied".
fn publish(staging: &Path, path: &Path) -> std::io::Result<()> {
    drop(std::fs::File::create_new(path)?);
    std::fs::rename(staging, path).inspect_err(|_| {
        let _ = std::fs::remove_file(path);
    })
}

#[cfg(test)]
#[path = "create_source_tests.rs"]
mod create_source_tests;
