//! Layout document validation and guarded disk persistence.
use quantick_workspace::layout_commit::LayoutSave;
use quantick_workspace::layout_document::{LayoutBook, parse};
use std::path::Path;

use crate::versioned_store::{self, Opened, Unusable};

/// In the cockpit home.
pub const LAYOUTS_FILE: &str = "layouts.toml";

/// The bundle section gate ([`crate::bundle`]).
///
/// # Errors
/// The layout parser's reason when the document is invalid.
pub fn validate(text: &str) -> Result<(), String> {
    parse(text).map(|_| ()).map_err(|error| error.to_string())
}

/// What [`load`] found on disk.
#[derive(Debug, PartialEq)]
pub enum Loaded {
    /// No file: the caller migrates or starts fresh.
    Missing,
    /// A file this build reads.
    Book(LayoutBook),
    /// A file this build refuses; none of it is used. It is set aside as
    /// `.unreadable-N` ([`crate::versioned_store`]); when `set_aside` is
    /// false the caller must not save at all.
    Refused { set_aside: bool },
}

#[must_use]
pub fn load(path: &Path) -> Loaded {
    let parse = |text: &str| parse(text).map_err(|error| Unusable::Unreadable(error.to_string()));
    match versioned_store::open(path, "Layouts", parse) {
        Opened::Loaded(book) => Loaded::Book(book),
        Opened::Missing => Loaded::Missing,
        Opened::SetAside(_) => Loaded::Refused { set_aside: true },
        Opened::Refused => Loaded::Refused { set_aside: false },
    }
}

/// Write the book via temp sibling + rename, so a crash leaves the previous
/// file. Returns whether it reached disk.
pub fn save(path: &Path, book: &LayoutBook) -> bool {
    if quantick_workspace::write_refusal::guard_write(path).is_err() {
        return false;
    }
    match toml::to_string_pretty(book) {
        Ok(text) => {
            if let Err(error) = crate::atomic_write::atomic_write(path, text) {
                tracing::warn!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "LAYOUTS_WRITE_FAILED",
                    path = %path.display(),
                    %error,
                    action = "layouts_not_saved",
                    "could not save the layouts"
                );
                return false;
            }
            true
        }
        Err(error) => {
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "LAYOUTS_WRITE_FAILED",
                %error,
                action = "layouts_not_saved",
                "could not encode the layouts"
            );
            false
        }
    }
}

/// Read the layouts file, else migrate the legacy indicator set, else start
/// with one empty layout. The flag is true when the file could be neither
/// read nor set aside: it must never be written back.
#[must_use]
pub fn load_or_starter(path: &Path, legacy_indicators: &Path) -> (LayoutBook, bool) {
    match load(path) {
        Loaded::Book(book) => (book, false),
        Loaded::Refused { set_aside, .. } => (LayoutBook::default(), !set_aside),
        Loaded::Missing => {
            let legacy = crate::indicator_state::load(legacy_indicators);
            if !legacy.is_empty() {
                tracing::info!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "LAYOUTS_MIGRATED",
                    indicators = legacy.len(),
                    action = "indicator_state_moved_into_layout_1",
                    "the indicator set became Layout 1"
                );
            }
            (LayoutBook::starter(legacy), false)
        }
    }
}

/// Carry out the commit policy's decision; the policy owns the debounce and
/// the blocked condition and has consumed the pending change.
pub fn act_on(path: &Path, book: &LayoutBook, decision: LayoutSave) {
    match decision {
        LayoutSave::Wait => {}
        LayoutSave::Write => {
            save(path, book);
        }
        LayoutSave::Blocked => tracing::warn!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "LAYOUTS_SAVE_BLOCKED",
            path = %path.display(),
            action = "file_left_untouched",
            "the layouts file could not be read at launch and was not set aside; this session's layouts are not written over it"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::indicator_state::{SavedIndicator, SavedInput, SavedKind};

    fn ema() -> SavedIndicator {
        SavedIndicator {
            kind: SavedKind::native("native.ema"),
            hidden: false,
            mouse_vertical_line: false,
            inputs: vec![SavedInput::Int(20), SavedInput::Source("close".to_owned())],
            plot_styles: Vec::new(),
        }
    }

    #[test]
    fn the_file_round_trips_and_refuses_what_it_cannot_read() {
        let dir = crate::scratch::ScratchDir::new("layouts");
        let path = dir.join(LAYOUTS_FILE);
        assert_eq!(load(&path), Loaded::Missing);

        let mut book = LayoutBook::starter(vec![ema()]);
        let second = book.create(Some("levels")).unwrap();
        book.switch(second).unwrap();
        save(&path, &book);
        assert_eq!(load(&path), Loaded::Book(book.clone()));
        assert!(validate(&std::fs::read_to_string(&path).unwrap()).is_ok());

        std::fs::write(&path, "version = 99\nactive = 1\nnext_id = 2\n").unwrap();
        assert_eq!(load(&path), Loaded::Refused { set_aside: true });
        assert!(
            crate::versioned_store::fixture::kept_as(&path, 1).exists(),
            "the refused file is set aside, never written over"
        );
        assert!(!path.exists());

        let invalid = "version = 1\nactive = 5\nnext_id = 2\n[[layouts]]\nid = 1\nname = \"a\"\n";
        assert!(validate(invalid).is_err_and(|reason| reason.contains("active")));
        assert!(validate("not = [toml").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_unusable_file_is_kept_through_a_save() {
        let dir = crate::scratch::ScratchDir::new("layouts-kept");
        crate::versioned_store::fixture::assert_kept_through_a_save(
            &dir.join(LAYOUTS_FILE),
            |path| assert_eq!(load(path), Loaded::Refused { set_aside: true }),
            |path| assert!(save(path, &LayoutBook::starter(vec![ema()]))),
        );
    }
}
