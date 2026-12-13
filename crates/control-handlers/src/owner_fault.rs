//! What a port's owner refused, in the owner's own words.
//!
//! The window, its stores and the pane models decide some refusals this crate
//! cannot name: a pane that rejects a bar, a file that did not write. They
//! cross a port as an [`OwnerFault`], so a caller tells an owner's refusal from
//! one of this crate's own and shows the sentence as it came.

use thiserror::Error;

/// A refusal an owner behind a port wrote, kept verbatim.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{0}")]
pub struct OwnerFault(String);

impl OwnerFault {
    /// The owner's `sentence`.
    #[must_use]
    pub fn new(sentence: impl Into<String>) -> Self {
        Self(sentence.into())
    }

    /// The owner's sentence, as it was written.
    #[must_use]
    pub fn sentence(&self) -> &str {
        &self.0
    }
}

#[cfg(test)]
#[path = "owner_fault_tests.rs"]
mod owner_fault_tests;
