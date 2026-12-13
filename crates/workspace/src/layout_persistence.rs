//! Reserve allocated IDs without saving pending layout names or configuration.
use super::LayoutBook;

impl LayoutBook {
    pub(crate) fn has_reserved_identities(&self, live: &Self) -> bool {
        self.next_id >= live.next_id
    }

    pub(crate) fn with_reserved_identities(&self, live: &Self) -> Self {
        let mut document = self.clone();
        document.next_id = document.next_id.max(live.next_id);
        document
    }
}

#[cfg(test)]
#[path = "layout_persistence_tests.rs"]
mod layout_persistence_tests;
