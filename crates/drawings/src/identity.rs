//! Identity promotion is metadata, never an undoable geometry edit.
use crate::{DrawingId, Drawings};
use quantick_workspace::drawing_identity::{DurableDrawingRef, IdentityUnavailable};

impl<T: Clone + PartialEq> Drawings<T> {
    /// Attach once, updating existing history so undo cannot strip a binding.
    /// Missing and duplicate runtime IDs are refused before any mutation.
    pub fn ensure_identity(
        &mut self,
        id: DrawingId,
        proposed: DurableDrawingRef,
    ) -> Result<DurableDrawingRef, IdentityUnavailable> {
        let mut matches = self.items.iter().filter(|item| item.id == id);
        let item = matches.next().ok_or(IdentityUnavailable::Missing)?;
        if matches.next().is_some() {
            return Err(IdentityUnavailable::Ambiguous);
        }
        if let Some(identity) = &item.durable_identity {
            return Ok(identity.clone());
        }
        let stamp = |items: &mut [crate::Drawing<T>]| {
            for item in items.iter_mut().filter(|item| item.id == id) {
                item.durable_identity = Some(proposed.clone());
            }
        };
        stamp(&mut self.items);
        for entry in self.undo.iter_mut().chain(self.redo.iter_mut()) {
            stamp(&mut entry.items);
        }
        if let Some(entry) = &mut self.gesture_baseline {
            stamp(&mut entry.items);
        }
        self.revision += 1;
        Ok(proposed)
    }
}

#[cfg(test)]
#[path = "identity_tests.rs"]
mod identity_tests;
