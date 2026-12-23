//! Deterministic layout write decisions. The shell supplies time and executes effects.
use std::time::{Duration, Instant};

pub const LAYOUTS_SAVE_DEBOUNCE: Duration = Duration::from_millis(1_000);
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutSave {
    /// Nothing to write, or the debounce window has not elapsed. The pending
    /// change, if there is one, is left pending.
    Wait,
    /// Write the book to the layouts path. The change is consumed.
    Write,
    /// There is a change, and this session may not write the file. The change
    /// is consumed and the caller reports it; see [`LayoutCommitPolicy::set_blocked`].
    Blocked,
}

pub struct LayoutCommitPolicy {
    dirty: bool,
    last_change: Option<Instant>,
    blocked: bool,
}

impl LayoutCommitPolicy {
    pub fn new(blocked: bool) -> Self {
        Self {
            dirty: false,
            last_change: None,
            blocked,
        }
    }
    pub fn set_blocked(&mut self, blocked: bool) {
        self.blocked = blocked;
    }
    #[must_use]
    pub fn is_blocked(&self) -> bool {
        self.blocked
    }
    /// State outright what the book owes the file, overriding anything marked
    /// while it was being put in place.
    ///
    /// The screen is the file's after an import; nothing has changed since —
    /// unless the book was made from an imported indicator set, which the file
    /// does not hold yet. Either way this is the last word, which is why it
    /// clears as readily as it sets.
    ///
    /// **Call it after the caller has finished seeding**, which is where the
    /// two assignments it replaces stood. `seed_new_panes` marks no change
    /// today, so the order is not observable and no test pins it — which is
    /// precisely why it is written here. A later reading of "these are just
    /// two flags" moves the call above the seeding; the day seeding does mark
    /// a change, an import begins writing the file back over itself and
    /// nothing fails to say so.
    pub fn settle(&mut self, changed: bool, now: Instant) {
        self.dirty = changed;
        self.last_change = changed.then_some(now);
    }

    /// Record that the book changed, and when.
    ///
    /// The flag and the clock move together or not at all. That is the whole
    /// point of this type.
    pub fn mark_changed(&mut self, now: Instant) {
        self.dirty = true;
        self.last_change = Some(now);
    }

    /// A write handed over at `since` never landed: its change is owed again,
    /// behind any edit made meanwhile.
    pub fn owe_since(&mut self, since: Instant) {
        self.dirty = true;
        self.last_change = Some(self.last_change.map_or(since, |last| last.max(since)));
    }

    /// Whether an edit is waiting for the debounce.
    ///
    /// A diagnostic observation for consumers. Only [`Self::take_save`] and
    /// [`Self::take_flush`] authorize and consume a write.
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// The frame's question: is there a change, and has it settled?
    ///
    /// `Wait` leaves the change pending. `Write` and `Blocked` both consume
    /// it, which is what the pre-existing `save_layouts_now` did — it cleared
    /// both flags before it checked whether it was allowed to write.
    pub fn take_save(&mut self, now: Instant) -> LayoutSave {
        let settled = self
            .last_change
            .is_some_and(|changed| now.duration_since(changed) >= LAYOUTS_SAVE_DEBOUNCE);
        if !settled {
            return LayoutSave::Wait;
        }
        self.take()
    }

    /// The way out on exit, and the moment before a bundle export reads the
    /// file: write now, whatever the debounce says.
    pub fn take_flush(&mut self) -> LayoutSave {
        self.take()
    }

    /// The half both questions share: consume a pending change and say where
    /// it goes. Split out so `Blocked` can never disagree with `Write` about
    /// what was consumed.
    fn take(&mut self) -> LayoutSave {
        if !self.dirty {
            return LayoutSave::Wait;
        }
        self.dirty = false;
        self.last_change = None;
        if self.blocked {
            LayoutSave::Blocked
        } else {
            LayoutSave::Write
        }
    }
}

#[cfg(test)]
#[path = "layout_commit_tests.rs"]
mod layout_commit_tests;
