//! Opening the drawing-preset file under the stores' rule for a file they
//! cannot use: an unreadable one is set aside, a newer one stays in place, and
//! the trader is told either way.

use std::path::PathBuf;

use quantick_drawings::presets::{self, PresetFileError, PresetStore};
use quantick_stores::versioned_store::{self, Unusable};

/// The store over `path`, after an unusable file there was dealt with. A file
/// left in place is never written: [`PresetStore::load_from`] sees to that.
#[must_use]
pub fn open(path: PathBuf) -> PresetStore {
    let parse = |text: &str| {
        presets::validate(text).map_err(|error| match error {
            PresetFileError::Unparsable(detail) => Unusable::Unreadable(detail),
            PresetFileError::Version(found) => {
                Unusable::of_version(found, presets::STORE_FORMAT_VERSION)
            }
        })
    };
    let _ = versioned_store::open(&path, "Drawing presets", parse);
    PresetStore::load_from(path)
}

#[cfg(test)]
#[path = "drawing_presets_tests.rs"]
mod tests;
