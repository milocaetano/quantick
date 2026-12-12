//! What a port's owner refused, in the owner's own words.
//!
//! The window, its stores and the pane models decide some refusals this crate
//! cannot name: a pane that rejects a bar, a file that did not write. They
//! cross a port as an [`OwnerFault`], so a caller tells an owner's refusal from
//! one of this crate's own and shows the sentence as it came.

use std::fmt;

/// A refusal an owner behind a port wrote, kept verbatim.
#[derive(Debug, Clone, PartialEq, Eq)]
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

impl fmt::Display for OwnerFault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for OwnerFault {}

#[cfg(test)]
mod tests {
    use super::OwnerFault;

    #[test]
    fn an_owner_fault_displays_the_owners_sentence_verbatim() {
        let fault = OwnerFault::new("The tab has closed");
        assert_eq!(fault.to_string(), "The tab has closed");
        assert_eq!(fault.sentence(), "The tab has closed");
    }
}
