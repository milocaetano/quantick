//! Editor decisions are deterministic; its adapter supplies elapsed milliseconds.
use crate::StoreError;
use crate::script_library::{
    MAX_SOURCE_BYTES, STRATEGY, ScriptDocument, ScriptEditorAction, ScriptEntry, ScriptLibrary,
    ScriptLibraryPort,
};
use quantick_indicators::script_runtime::{SCRIPT_EXTENSION, script_stem};

pub const DEBOUNCE_MS: u64 = 350;

/// The first free name for an editable copy of `id`:
/// `<stem>-copy.js`, then `<stem>-copy-2.js` and on. A character a new name
/// may not hold becomes `-`, the stem is cut to keep the name within 128
/// bytes, and names `entries` holds in any case are skipped.
#[must_use]
pub fn copy_id(id: &str, entries: &[ScriptEntry]) -> String {
    let taken = |name: &str| (entries.iter()).any(|entry| entry.name.eq_ignore_ascii_case(name));
    let id = id.strip_prefix(STRATEGY).unwrap_or(id);
    let allowed = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    let stem: String = (script_stem(id).unwrap_or(id).chars())
        .map(|c| if allowed(c) { c } else { '-' })
        .collect();
    (1..)
        .map(|n| {
            let tail = match n {
                1 => format!("-copy.{SCRIPT_EXTENSION}"),
                n => format!("-copy-{n}.{SCRIPT_EXTENSION}"),
            };
            format!("{}{tail}", &stem[..stem.len().min(128 - tail.len())])
        })
        .find(|name| !taken(name))
        .unwrap_or_default()
}

impl ScriptLibrary {
    /// [`copy_id`] among the names of the library `id` belongs to.
    #[must_use]
    pub fn free_copy_id(&self, id: &str) -> String {
        match self.strategy(id) {
            Some((strategies, _)) => copy_id(id, strategies.entries()),
            None => copy_id(id, self.entries()),
        }
    }
}

#[derive(Default, Debug, PartialEq)]
pub struct ScriptEditor {
    pub document: Option<ScriptDocument>,
    pub diagnostics: Option<String>,
    pub dirty: bool,
    pub revision: u64,
    pub compiling: bool,
    validated_inputs: Option<Vec<quantick_indicators::InputSpec>>,
    pending_since: Option<u64>,
    pending: bool,
    pending_edit: bool,
    /// The draft came from a call, whose contract saves it once idle.
    by_call: bool,
    /// The idle save writes this revision, so its publish is owed.
    autosaved: bool,
    /// The source the file holds, as last read or written.
    on_file: String,
    /// Something else saved the file while the draft had unsaved edits.
    saved_elsewhere: bool,
}

impl ScriptEditor {
    pub fn dispatch(
        &mut self,
        library: &mut dyn ScriptLibraryPort,
        action: ScriptEditorAction,
    ) -> Result<Option<ScriptDocument>, StoreError> {
        match action {
            ScriptEditorAction::Inspect => (),
            ScriptEditorAction::Open { id } => {
                if self.dirty || (self.pending && self.pending_edit) {
                    return Err(StoreError::invalid(
                        "the source is not saved yet: save it or discard the edits, then open",
                    ));
                }
                let document = library.read(&id)?;
                self.reset(Some(document));
            }
            ScriptEditorAction::Copy { id, new_id } => {
                if self.dirty || (self.pending && self.pending_edit) {
                    return Err(StoreError::invalid(
                        "the source is not saved yet: save it or discard the edits, then copy",
                    ));
                }
                let document = library.copy(&id, &new_id)?;
                self.reset(Some(document));
            }
            ScriptEditorAction::ReplaceSource { source } => self.edit(source, true)?,
            ScriptEditorAction::Type { source } => self.edit(self.file_text(&source), false)?,
            ScriptEditorAction::Save => {
                let document = self
                    .document
                    .as_ref()
                    .ok_or_else(|| StoreError::invalid("open a script first"))?;
                if document.read_only {
                    return Err(StoreError::invalid(
                        "built-in and plugin scripts are read-only; create an editable copy",
                    ));
                }
                let file = if self.dirty {
                    library.read(&document.id).ok().map(|file| file.source)
                } else {
                    None
                };
                // A file that already holds this source is not written again.
                // Unless the idle save wrote it, `script.save` did and applies
                // it, so validation has nothing left to publish.
                let written = file.as_ref() == Some(&document.source);
                if let Some(newer) = file.filter(|file| !written && *file != self.on_file) {
                    self.follow(newer);
                    return Err(StoreError::invalid(
                        "something else saved this script meanwhile; save again to replace that version",
                    ));
                }
                if self.dirty && written {
                    self.pending_edit &= self.autosaved;
                    // Checked again: a failed idle save left its error behind.
                    self.diagnostics = None;
                    self.pending_since = None;
                    self.pending = true;
                } else if self.dirty {
                    library.save(document)?;
                    self.pending = true;
                    self.pending_edit = true;
                }
                if self.dirty {
                    let source = document.source.clone();
                    self.wrote(source);
                }
                self.dirty = false;
            }
            ScriptEditorAction::Discard => self.edit(self.on_file.clone(), true)?,
            ScriptEditorAction::Close => {
                if self.unsaved().is_some() {
                    return Err(StoreError::invalid(
                        "the source is not saved yet: save it or discard the edits, then close",
                    ));
                }
                self.reset(None);
            }
        }
        Ok(self.document.clone())
    }
    /// Take `source` as the draft; one the file already holds is not an edit.
    fn edit(&mut self, source: String, by_call: bool) -> Result<(), StoreError> {
        if source.len() > MAX_SOURCE_BYTES {
            return Err(StoreError::invalid("source exceeds 256 KiB"));
        }
        let document =
            (self.document.as_mut()).ok_or_else(|| StoreError::invalid("open a script first"))?;
        if document.read_only {
            return Err(StoreError::invalid(
                "built-in and plugin scripts are read-only; create an editable copy",
            ));
        }
        // A call that repeats what was typed still has it saved.
        let takes_over = by_call && self.dirty && !self.by_call;
        if document.source == source && !takes_over {
            return Ok(());
        }
        self.dirty = source != self.on_file;
        document.source = source;
        self.by_call = by_call;
        self.saved_elsewhere &= self.dirty && !by_call;
        self.revision += 1;
        // An idle save not applied yet stays owed while typing goes on.
        self.pending_edit |= self.dirty && by_call;
        self.autosaved = false;
        self.check_again();
        Ok(())
    }
    fn check_again(&mut self) {
        self.pending_since = None;
        self.pending = true;
        self.diagnostics = None;
        self.validated_inputs = None;
    }
    /// The draft with its lines ended by `\n`, as a text field edits it.
    #[must_use]
    pub fn text(&self) -> String {
        (self.document.as_ref()).map_or_else(String::new, |file| file.source.replace("\r\n", "\n"))
    }
    /// `text` from the text field, its lines ended as the file ends them.
    #[must_use]
    pub fn file_text(&self, text: &str) -> String {
        let text = text.replace("\r\n", "\n");
        if self.on_file.contains("\r\n") {
            text.replace('\n', "\r\n")
        } else {
            text
        }
    }
    /// The source the file holds, which discarding the edits goes back to.
    #[must_use]
    pub fn on_file(&self) -> &str {
        &self.on_file
    }
    /// The open script, while its draft is not what its file holds.
    #[must_use]
    pub fn unsaved(&self) -> Option<&ScriptDocument> {
        (self.document.as_ref()).filter(|file| !file.read_only && file.source != self.on_file)
    }
    /// Something else saved the file under unsaved edits, and nobody has
    /// chosen between the two yet.
    #[must_use]
    pub fn saved_elsewhere(&self) -> bool {
        self.saved_elsewhere
    }
    /// The source on file was sent to the charts running it.
    pub fn applied(&mut self) {
        self.pending_edit = false;
    }
    /// The editor itself wrote `source` to the file.
    pub fn wrote(&mut self, source: String) {
        self.on_file = source;
        self.saved_elsewhere = false;
    }
    /// The file holds `source` now. A draft without edits follows it, and any
    /// check of the older text is dropped; one with edits stays and the
    /// trader is asked.
    pub fn follow(&mut self, source: String) {
        let Some(document) = self.document.as_mut().filter(|_| source != self.on_file) else {
            return;
        };
        self.on_file.clone_from(&source);
        if document.source == source {
            self.dirty = false;
            self.saved_elsewhere = false;
            // Whoever saved it applies it.
            self.pending_edit = false;
            if self.diagnostics.is_some() {
                self.check_again();
            }
        } else if self.dirty {
            self.saved_elsewhere = true;
        } else {
            document.source = source;
            self.revision += 1;
            self.pending_edit = false;
            self.autosaved = false;
            self.check_again();
        }
    }
    fn reset(&mut self, document: Option<ScriptDocument>) {
        self.on_file = (document.as_ref()).map_or_else(String::new, |file| file.source.clone());
        self.by_call = false;
        self.saved_elsewhere = false;
        self.document = document;
        self.revision += 1;
        self.diagnostics = None;
        self.dirty = false;
        self.compiling = false;
        self.pending_since = None;
        self.pending = self.document.is_some();
        self.pending_edit = false;
        self.autosaved = false;
        self.validated_inputs = None;
    }
    /// At most one outstanding compile; later edits stay pending until it completes.
    pub fn due(&mut self, now_ms: u64) -> Option<(u64, ScriptDocument)> {
        if !self.pending || self.compiling {
            return None;
        }
        let since = self.pending_since.get_or_insert(now_ms);
        if now_ms.saturating_sub(*since) < DEBOUNCE_MS {
            return None;
        }
        self.compiling = true;
        // An outside save waits for the trader's answer, never written over.
        self.autosaved |= self.dirty && self.by_call && !self.saved_elsewhere;
        Some((self.revision, self.document.clone()?))
    }
    /// Reject a completion for an older edit or an editor that has been closed.
    pub fn complete(
        &mut self,
        revision: u64,
        error: Option<String>,
        inputs: Vec<quantick_indicators::InputSpec>,
    ) -> bool {
        self.compiling = false;
        if revision != self.revision {
            return false;
        }
        self.validated_inputs = error.is_none().then_some(inputs);
        self.diagnostics = error;
        self.pending_since = None;
        self.pending = false;
        self.dirty &= !self.autosaved;
        self.pending_edit &= self.dirty;
        true
    }
    /// Includes the idle debounce, even when opening source on an idle chart.
    pub fn validation_pending(&self) -> bool {
        self.pending || self.compiling
    }
    /// An edited source is still to be applied to the charts running it.
    pub fn source_edit_pending(&self) -> bool {
        self.pending_edit
    }
    /// Whether the check that is due first writes the draft to its file.
    pub fn saves_when_idle(&self) -> bool {
        self.dirty && self.autosaved
    }
    /// Whether a clean check of the draft is applied to the charts: only when
    /// the file holds it, never a draft still being typed.
    pub fn publishes(&self) -> bool {
        self.pending_edit && (self.autosaved || !self.dirty)
    }
    /// A saved-but-unvalidated edit and a lagging worker declaration cannot
    /// authorize a numeric edit. Equal declarations preserve FIFO reload/apply.
    pub fn inputs_ready(&self, current: &[quantick_indicators::InputSpec]) -> bool {
        !self.dirty
            && !self.validation_pending()
            && self.diagnostics.is_none()
            && self
                .validated_inputs
                .as_ref()
                .is_some_and(|validated| validated == current)
    }
}

#[cfg(test)]
#[path = "script_editor_tests.rs"]
mod script_editor_tests;
