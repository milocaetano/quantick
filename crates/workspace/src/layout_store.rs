//! Resolved layout document storage and commit policy, independent of presentation.
use crate::{
    layout_commit::{LayoutCommitPolicy, LayoutSave},
    layout_document::{LayoutBook, LayoutId},
    market_settings_store::MarketSettingsStore,
    pending_write::{PendingWrite, WriteAnswer},
    session::LayoutSession,
};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::time::Instant;

/// The layout book, and the one rule that decides when it reaches disk.
///
/// The pure commit policy owns the dirty/timestamp/blocked transition. This
/// handle associates its effects with the already resolved layout path.
pub struct LayoutStore {
    /// The workspace's layouts: the strip's tabs and their indicator sets.
    /// See [`crate::layout_document`].
    session: LayoutSession,
    saved: LayoutBook,
    configuration_autosave: bool,
    /// Where the layouts persist. Handed in, never resolved here.
    path: PathBuf,
    policy: LayoutCommitPolicy,
    write: PendingWrite<LayoutBook>,
    /// What stays with a market whichever layout shows it.
    market: MarketSettingsStore,
    /// Bumped with every change the book owes the file: a cheap signal that
    /// what a pane's layout holds may have moved.
    revision: u64,
}

impl LayoutStore {
    /// A store over a book already loaded, at a path already resolved.
    ///
    /// `blocked` comes from the load: it is the "could not read it and could
    /// not set it aside" answer, which only the loader can give.
    pub fn new(book: LayoutBook, path: PathBuf, blocked: bool) -> Self {
        let market = MarketSettingsStore::beside(&path);
        Self {
            saved: book.clone(),
            configuration_autosave: false,
            session: LayoutSession::new(book),
            path,
            policy: LayoutCommitPolicy::new(blocked),
            write: PendingWrite::default(),
            market,
            revision: 0,
        }
    }

    /// The store beside `market`, which the caller opened and migrated.
    #[must_use]
    pub fn with_market(mut self, market: MarketSettingsStore) -> Self {
        self.market = market;
        self
    }

    pub fn market(&self) -> &MarketSettingsStore {
        &self.market
    }
    pub fn market_mut(&mut self) -> &mut MarketSettingsStore {
        &mut self.market
    }

    /// The book, for the strip, the menu and the control plane to read.
    pub fn book(&self) -> &LayoutBook {
        self.session.book()
    }

    pub fn session(&self) -> &LayoutSession {
        &self.session
    }
    pub fn session_mut(&mut self) -> &mut LayoutSession {
        &mut self.session
    }

    /// Redirect a fixture without exposing the document or commit policy.
    #[cfg(any(test, feature = "test-support"))]
    pub fn set_path(&mut self, path: PathBuf) {
        self.market
            .set_path(path.with_file_name(crate::market_settings::MARKET_SETTINGS_FILE));
        self.path = path;
    }

    /// Where the layouts persist.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Note that the file could not be read at launch, so this session's book
    /// must not replace it.
    pub fn set_blocked(&mut self, blocked: bool) {
        self.policy.set_blocked(blocked);
    }

    /// Replace the book wholesale — a workspace bundle landing, or a reset.
    ///
    /// Deliberately silent about the flags. The caller has work to do between
    /// putting the book in place and knowing what it owes the file (it seeds
    /// panes, which marks changes of its own), so the pending state is stated
    /// afterwards by [`Self::settle`] rather than guessed at here.
    pub fn set_book(&mut self, book: LayoutBook) {
        self.saved = book.clone();
        self.session.replace_book(book);
        self.revision += 1;
    }

    pub fn settle(&mut self, changed: bool, now: Instant) {
        self.revision += u64::from(changed);
        self.policy.settle(changed, now);
    }
    pub fn mark_changed(&mut self, now: Instant) {
        self.revision += 1;
        self.policy.mark_changed(now);
    }
    /// See the field: moves whenever the book changed.
    pub fn revision(&self) -> u64 {
        self.revision
    }
    /// After a desk is read: [`LayoutSession::prune_private`], owing the file
    /// the change.
    pub fn prune_private(
        &mut self,
        named: impl IntoIterator<Item = LayoutId>,
        awaited: BTreeSet<LayoutId>,
        now: Instant,
    ) {
        if self.session.prune_private(named, awaited) {
            self.mark_changed(now);
        }
    }
    pub fn set_configuration_autosave(&mut self, on: bool) -> bool {
        let changed = self.configuration_autosave != on;
        self.configuration_autosave = on;
        changed
    }

    #[must_use]
    pub fn persistence_document(&self) -> LayoutBook {
        if self.configuration_autosave {
            self.book().clone()
        } else {
            self.saved.with_reserved_identities(self.book())
        }
    }

    #[must_use]
    pub fn commit_document(&self) -> LayoutBook {
        self.book().clone()
    }

    #[must_use]
    pub fn configuration_changed(&self) -> bool {
        self.book() != &self.saved
    }

    /// Drawing writes must wait until newly allocated layout identities and
    /// their allocator high-water mark have reached the layout file.
    #[must_use]
    pub fn identities_reserved(&self) -> bool {
        self.saved.has_reserved_identities(self.book())
    }

    pub fn note_saved(&mut self, written: LayoutBook) {
        self.saved = written;
        if self.persistence_document() == self.saved {
            let _ = self.policy.take_flush();
        }
    }

    /// `written` is on its way to the disk, handed over at `now`. Until it
    /// ends the file counts as holding what it held before.
    pub fn begin_write(&mut self, written: Receiver<WriteAnswer<LayoutBook>>, now: Instant) {
        self.write.begin(written, now);
    }

    /// Whether a write of this file is still under way.
    #[must_use]
    pub fn is_writing(&self) -> bool {
        self.write.is_under_way()
    }

    /// Take in a write that ended: saved, or owed again from `now`.
    pub fn poll_write(&mut self, now: Instant) {
        match self.write.poll() {
            Some(Some(written)) => self.note_saved(written),
            Some(None) => self.note_write_failed(now),
            None => {}
        }
    }

    /// Wait for the write under way, if any: whoever writes or reads the file
    /// next does it after this.
    pub fn finish_write(&mut self) {
        match self.write.finish() {
            Some((Some(written), _)) => self.note_saved(written),
            Some((None, since)) => self.policy.owe_since(since),
            None => {}
        }
    }

    /// Take in the writes of either file that ended.
    pub fn poll_writes(&mut self, now: Instant) {
        self.poll_write(now);
        self.market.poll_write(now);
    }

    /// Wait for the writes of both files.
    pub fn finish_writes(&mut self) {
        self.finish_write();
        self.market.finish_write();
    }

    #[must_use]
    pub fn is_blocked(&self) -> bool {
        self.policy.is_blocked()
    }

    pub fn note_write_failed(&mut self, now: Instant) {
        self.policy.mark_changed(now);
    }

    pub fn take_save(&mut self, now: Instant) -> LayoutSave {
        self.policy.take_save(now)
    }
    pub fn take_flush(&mut self) -> LayoutSave {
        self.policy.take_flush()
    }
    pub fn is_dirty(&self) -> bool {
        self.policy.is_dirty()
    }
}

#[cfg(test)]
#[path = "layout_store_tests.rs"]
mod layout_store_tests;
