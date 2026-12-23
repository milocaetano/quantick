//! Editor decisions are deterministic; its adapter supplies elapsed milliseconds.
use crate::StoreError;
use crate::script_library::{
    MAX_SOURCE_BYTES, ScriptDocument, ScriptEditorAction, ScriptEntry, ScriptLibraryPort,
};
use quantick_indicators::script_runtime::ScriptLanguage;

pub const DEBOUNCE_MS: u64 = 350;

/// The first free name for an editable copy of `id`, in `id`'s language:
/// `<stem>-copy.js`, then `<stem>-copy-2.js` and on. A character a new name
/// may not hold becomes `-`, the stem is cut to keep the name within 128
/// bytes, and names `entries` holds in any case are skipped.
#[must_use]
pub fn copy_id(id: &str, entries: &[ScriptEntry]) -> String {
    let taken = |name: &str| (entries.iter()).any(|entry| entry.name.eq_ignore_ascii_case(name));
    let extension = (ScriptLanguage::of(id).unwrap_or(ScriptLanguage::JavaScript)).extension();
    let allowed = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    let stem: String = (ScriptLanguage::stem(id).unwrap_or(id).chars())
        .map(|c| if allowed(c) { c } else { '-' })
        .collect();
    (1..)
        .map(|n| {
            let tail = match n {
                1 => format!("-copy.{extension}"),
                n => format!("-copy-{n}.{extension}"),
            };
            format!("{}{tail}", &stem[..stem.len().min(128 - tail.len())])
        })
        .find(|name| !taken(name))
        .unwrap_or_default()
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
    /// The idle autosave writes this revision, so its publish is owed.
    autosaved: bool,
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
                        "the source is not saved yet: wait a moment or Run it, then open",
                    ));
                }
                let document = library.read(&id)?;
                self.reset(Some(document));
            }
            ScriptEditorAction::Copy { id, new_id } => {
                if self.dirty || (self.pending && self.pending_edit) {
                    return Err(StoreError::invalid(
                        "the source is not saved yet: wait a moment or Run it, then copy",
                    ));
                }
                let document = library.copy(&id, &new_id)?;
                self.reset(Some(document));
            }
            ScriptEditorAction::ReplaceSource { source } => {
                if source.len() > MAX_SOURCE_BYTES {
                    return Err(StoreError::invalid("source exceeds 256 KiB"));
                }
                let document = self
                    .document
                    .as_mut()
                    .ok_or_else(|| StoreError::invalid("open a script first"))?;
                if document.read_only {
                    return Err(StoreError::invalid(
                        "built-in scripts are read-only; create an editable copy",
                    ));
                }
                if document.source != source {
                    document.source = source;
                    self.dirty = true;
                    self.revision += 1;
                    self.pending_since = None;
                    self.pending = true;
                    self.pending_edit = true;
                    self.autosaved = false;
                    self.diagnostics = None;
                    self.validated_inputs = None;
                }
            }
            ScriptEditorAction::Save => {
                let document = self
                    .document
                    .as_ref()
                    .ok_or_else(|| StoreError::invalid("open a script first"))?;
                if document.read_only {
                    return Err(StoreError::invalid(
                        "built-in scripts are read-only; create an editable copy",
                    ));
                }
                // A file that already holds this source is not written again.
                // Unless the autosave wrote it, `script.save` did and applies
                // it, so validation has nothing left to publish.
                let written = || {
                    (library.read(&document.id)).is_ok_and(|file| file.source == document.source)
                };
                if self.dirty && written() {
                    self.pending_edit &= self.autosaved;
                    // Checked again: a failed autosave left its error behind.
                    self.diagnostics = None;
                    self.pending_since = None;
                    self.pending = true;
                } else if self.dirty {
                    library.save(document)?;
                    self.pending = true;
                    self.pending_edit = true;
                }
                self.dirty = false;
            }
            ScriptEditorAction::Close => {
                if self.pending && self.pending_edit {
                    return Err(StoreError::invalid(
                        "wait for source validation before closing",
                    ));
                }
                if self.dirty {
                    return Err(StoreError::invalid(
                        "the source is not saved yet: wait a moment or Run it, then close",
                    ));
                }
                self.reset(None);
            }
        }
        Ok(self.document.clone())
    }
    fn reset(&mut self, document: Option<ScriptDocument>) {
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
        self.autosaved |= self.dirty;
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
        self.dirty = false;
        self.pending_since = None;
        self.pending = false;
        self.pending_edit = false;
        true
    }
    /// Includes the idle debounce, even when opening source on an idle chart.
    pub fn validation_pending(&self) -> bool {
        self.pending || self.compiling
    }
    /// Only an edited source completion may publish a replacement to the chart.
    pub fn source_edit_pending(&self) -> bool {
        self.pending_edit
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
