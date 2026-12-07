//! One drawing's edits by id (rename, lock, hide, bring to front) and the
//! pane-wide show all / unlock all, decided here so a call and the hand land
//! the same undo step. Each answers whether it moved: a repeat records
//! nothing ([`Drawings::revision`] stays put).

use crate::{DrawingId, Drawings, ToolCatalog};

#[cfg(test)]
#[path = "object_edit_tests.rs"]
mod object_edit_tests;

/// An edit of one drawing this chart shows, by id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ObjectEdit {
    /// Give it a name; [`Drawings::rename_at`]'s rule for blank input.
    Rename(String),
    SetLocked(bool),
    SetHidden(bool),
    /// Make it the topmost object, painted last and hit first.
    BringToFront,
}

/// Why an [`ObjectEdit`] was not applied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditRefusal {
    /// This chart does not show a drawing with that id.
    Unknown,
    /// Another layout lends it through "All windows": locking it is that
    /// layout's, as [`Drawings::set_all_locked`] leaves it.
    NotOwned,
}

/// An edit of every drawing this chart owns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaneEdit {
    /// Lift the pane's hide-all; each object's own eye stays as it is.
    ShowAll,
    /// Unlock every drawing this chart owns ([`Drawings::owns`]).
    UnlockAll,
}

impl ObjectEdit {
    /// Apply this edit to drawing `id` as one undo step; answers whether it
    /// moved.
    ///
    /// # Errors
    /// An id this chart does not show, and a lock of a mark it does not own.
    pub fn apply<T: ToolCatalog>(
        &self,
        drawings: &mut Drawings<T>,
        id: DrawingId,
    ) -> Result<bool, EditRefusal> {
        let index = drawings.shown_index_of(id).ok_or(EditRefusal::Unknown)?;
        let revision = drawings.revision();
        match self {
            Self::Rename(name) => drawings.rename_at(index, name),
            Self::SetLocked(locked) => {
                if !drawings.owns(&drawings.items()[index]) {
                    return Err(EditRefusal::NotOwned);
                }
                drawings.set_locked_at(index, *locked);
            }
            Self::SetHidden(hidden) => drawings.set_hidden_at(index, *hidden),
            Self::BringToFront => drawings.bring_to_front(index),
        }
        Ok(drawings.revision() != revision)
    }
}

impl PaneEdit {
    /// Apply this edit as one undo step; answers whether it moved.
    pub fn apply<T: Clone + PartialEq>(self, drawings: &mut Drawings<T>) -> bool {
        let revision = drawings.revision();
        match self {
            Self::ShowAll => drawings.set_all_hidden(false),
            Self::UnlockAll => drawings.set_all_locked(false),
        }
        drawings.revision() != revision
    }
}
