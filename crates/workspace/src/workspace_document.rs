//! Workspace file document shared by desktop and headless arrangement consumers.
use crate::arrangement_document::{SavedChrome, SavedTab};
use serde::{Deserialize, Serialize};

/// Bumped on breaking format changes; the persistence adapter migrates an
/// older version and refuses a newer one. v2 holds starred tools only at the
/// top level, never inside a `[chrome]` table. v3 writes a tab's workspace
/// recipes with one `panes` list, which a build reading 2 would drop.
pub const FORMAT_VERSION: u32 = 3;

/// The workspace as a whole: what the app opens on.
///
/// [`Workspace::default`] is "nothing saved" — an empty tab list and no
/// chrome, which is precisely the state a fresh install is in, so every
/// consumer's "no file" path and its "empty file" path are the same code.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Workspace {
    version: u32,
    /// Whether closing the window writes configuration. Off unless explicitly
    /// enabled; drawing persistence has its own policy.
    #[serde(default)]
    pub save_on_exit: bool,
    /// Whether a tab's layout edits are written into its workspace as they are
    /// made ("auto save layout changes"). Off when absent; explicit stored
    /// values survive upgrades. A fact about this desk, beside
    /// `save_on_exit`.
    #[serde(default)]
    pub auto_save: bool,
    /// The window's inner size in points, as it was last saved.
    #[serde(default)]
    pub window: Option<[f32; 2]>,
    /// Which tab was on screen, as an index into `tabs`.
    #[serde(default)]
    pub active_tab: usize,
    /// The open markets, left to right as the strip showed them.
    #[serde(default)]
    pub tabs: Vec<SavedTab>,
    /// Tabs whose feed or symbol the configuration did not offer at the last
    /// restore, kept verbatim and reopened once it does again.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parked: Vec<SavedTab>,
    /// The chrome around them.
    #[serde(default)]
    pub chrome: Option<SavedChrome>,
    /// Arrangements the trader named and kept, newest last.
    ///
    /// Bookmarks, not startup settings: naming one never changes what the app
    /// opens on. The two are separate because the reason to name an
    /// arrangement is usually to have somewhere to come back *to*, and a
    /// "save this so I can return to it" that silently redefined the startup
    /// screen would be the opposite of a safety net.
    ///
    /// Absent in files written before named workspaces existed, which is why
    /// it defaults rather than bumping the format version — an older file is
    /// a workspace with no bookmarks, not an unreadable one.
    #[serde(default)]
    pub saved: Vec<NamedArrangement>,
    /// The folder Market Replay reads recordings from, as the trader last
    /// pointed it.
    ///
    /// Top-level rather than inside [`SavedChrome`] for the same reason
    /// `save_on_exit` is: it is a fact about this installation, not about an
    /// arrangement of panes — opening a named bookmark must never silently
    /// re-point where the trader's recordings live.
    ///
    /// `None` means "never chosen", which is what a file written before this
    /// field existed says, and resolves to the default home rather than to
    /// nothing.
    #[serde(default)]
    pub replay_folder: Option<String>,
    /// Whether opening a recording joins the session day before it, and a
    /// download fetches that day's tape as well.
    ///
    /// Top-level beside `replay_folder`, and written the moment the tick
    /// changes, for the same reason: it is a standing choice about how the
    /// trader rehearses, not a description of one arrangement of panes.
    ///
    /// Deliberately *not* in the app store's local-key list, unlike the folder above. The
    /// folder names a path on this machine and cannot travel; wanting
    /// yesterday on the chart is a way of working, and travels with a shared
    /// cockpit exactly as a starred tool does.
    ///
    /// `None` means "never chosen" — which is what every file written before
    /// this field existed says — and resolves to joining the day before, the
    /// answer a trader rehearsing an open gave when asked.
    #[serde(default)]
    pub replay_day_before: Option<bool>,
    /// Starred drawing tools pinned to the rail, by tool id, in the order the
    /// trader starred them.
    ///
    /// Top-level for the reason `replay_folder` is, and it is the same reason
    /// twice: this is a standing choice about how the trader works, not a
    /// description of one arrangement of panes. Kept inside [`SavedChrome`] it
    /// was written only when the whole cockpit was — so a crash or a session
    /// with autosave off lost it — and opening a bookmark saved before the
    /// star existed replaced the rail's pinned section with that bookmark's
    /// emptiness. Up here it is written the moment a star is clicked and
    /// nothing that restores an arrangement touches it.
    ///
    /// Empty means "nothing starred", which is also what a file written before
    /// the field existed says once the app loader has lifted anything the old chrome
    /// key held.
    ///
    /// Deliberately *not* in the app store's local-key list, unlike the folder above: a
    /// starred tool is part of the cockpit being shared, and it travelled in a
    /// bundle back when it lived in the chrome. Where the trader's recordings
    /// live is a fact about their machine; which tools they keep at hand is
    /// not, and a colleague opening the bundle wants the rail that goes with
    /// the screen.
    #[serde(default)]
    pub favorite_tools: Vec<String>,
    /// Workspace files exported or imported recently, newest first.
    ///
    /// Paths, not arrangements: the file on disk is the truth, and a copy
    /// kept here would go stale the moment the trader re-exported over it.
    /// An entry whose file has since gone is dropped when the menu is built
    /// rather than when it is clicked — the same rule
    /// the app restoration filter applies to tabs: every name in a menu opens
    /// something.
    ///
    /// Here rather than in [`SavedChrome`] because it is a fact about this
    /// installation, not about an arrangement of panes — opening a bookmark
    /// must not rewrite which files the trader visited.
    #[serde(default)]
    pub recent_workspaces: Vec<String>,
    /// Whether reading the file put an unknown bar rule on the default.
    #[serde(skip)]
    pub replaced_bars: bool,
}

/// One named arrangement: everything a workspace records about the window,
/// under a name the trader chose.
///
/// The same shape as the startup arrangement above, deliberately — one thing
/// is being described either way, and `capture`/`apply` in the app run the
/// same code for both. `save_on_exit` is not here: it governs the *file*, not
/// any one arrangement in it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NamedArrangement {
    /// What the trader called it. Unique within the file — saving over an
    /// existing name replaces it, which is what "save as" means everywhere
    /// else and spares the menu a list of five things called "scalp".
    pub name: String,
    /// The window's inner size in points.
    #[serde(default)]
    pub window: Option<[f32; 2]>,
    /// Which tab was on screen.
    #[serde(default)]
    pub active_tab: usize,
    /// The open markets, left to right.
    #[serde(default)]
    pub tabs: Vec<SavedTab>,
    /// Its tabs for markets the configuration does not offer; see
    /// [`Workspace::parked`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parked: Vec<SavedTab>,
    /// The chrome around them.
    #[serde(default)]
    pub chrome: Option<SavedChrome>,
}

/// Longest a workspace name may be.
///
/// The names sit in a menu, and a name wider than the menu is a name the
/// trader cannot read back — which defeats the point of naming it. Generous
/// enough for "scalp WIN manhã" and short enough to stay one line.
pub const MAX_WORKSPACE_NAME: usize = 40;

/// Clean up a name typed into the Save-as box: trimmed, collapsed whitespace,
/// truncated at [`MAX_WORKSPACE_NAME`]. `None` when nothing is left.
///
/// Whitespace is collapsed rather than rejected so " scalp  win " and
/// "scalp win" are the same bookmark; a trader who typed two spaces did not
/// mean to create a second one.
#[must_use]
pub fn clean_workspace_name(raw: &str) -> Option<String> {
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return None;
    }
    Some(collapsed.chars().take(MAX_WORKSPACE_NAME).collect())
}

impl Default for Workspace {
    fn default() -> Self {
        Self {
            version: FORMAT_VERSION,
            save_on_exit: false,
            auto_save: false,
            window: None,
            active_tab: 0,
            tabs: Vec::new(),
            parked: Vec::new(),
            chrome: None,
            saved: Vec::new(),
            replay_folder: None,
            replay_day_before: None,
            favorite_tools: Vec::new(),
            recent_workspaces: Vec::new(),
            replaced_bars: false,
        }
    }
}

impl Workspace {
    /// Store each script under the name `current` gives its saved one, in every
    /// recipe a tab holds: open, parked or in a named arrangement.
    pub fn rename_scripts(&mut self, current: impl Fn(&str) -> &str) {
        let named =
            (self.saved.iter_mut()).flat_map(|one| one.tabs.iter_mut().chain(&mut one.parked));
        for tab in (self.tabs.iter_mut()).chain(&mut self.parked).chain(named) {
            let held = [&mut tab.workspace_copy, &mut tab.workspace_settled];
            for recipe in (held.into_iter().flatten()).chain(tab.workspace_parked.values_mut()) {
                recipe.rename_scripts(&current);
            }
        }
    }

    /// The encoded version, retained even when this reader cannot use it.
    #[must_use]
    pub const fn format_version(&self) -> u32 {
        self.version
    }

    /// Stamp the already-cloned write document with this format's version.
    /// Reading/refusing unknown versions remains the persistence adapter's job.
    #[must_use]
    pub fn into_current_format(mut self) -> Self {
        self.version = FORMAT_VERSION;
        self
    }

    /// A workspace describing a window as it stands.
    ///
    /// The format version is this build's, always — it is a property of the
    /// file, never something a caller chooses, which is why it is not a
    /// parameter and the field stays private.
    #[must_use]
    pub fn new(
        save_on_exit: bool,
        window: Option<[f32; 2]>,
        active_tab: usize,
        tabs: Vec<SavedTab>,
        chrome: Option<SavedChrome>,
    ) -> Self {
        Self {
            version: FORMAT_VERSION,
            save_on_exit,
            auto_save: false,
            window,
            active_tab,
            tabs,
            parked: Vec::new(),
            chrome,
            saved: Vec::new(),
            replay_folder: None,
            replay_day_before: None,
            favorite_tools: Vec::new(),
            recent_workspaces: Vec::new(),
            replaced_bars: false,
        }
    }

    /// The same, with the desk's autosave choice as the book holds it.
    #[must_use]
    pub fn with_auto_save(mut self, auto_save: bool) -> Self {
        self.auto_save = auto_save;
        self
    }

    /// The same, carrying the recently visited workspace files through.
    ///
    /// A separate constructor for the reason [`Workspace::with_saved`] is:
    /// the list comes off disk, not off the screen, so every capture site
    /// would otherwise have to remember to thread it.
    #[must_use]
    pub fn with_recent(mut self, recent: Vec<String>) -> Self {
        self.recent_workspaces = recent;
        self
    }

    /// The same, carrying the replay folder through.
    ///
    /// Separate from [`Workspace::new`] for the reason [`Workspace::with_saved`]
    /// is: the folder is a standing choice read off disk, not something the
    /// live window describes, and every capture site would otherwise have to
    /// remember to thread it.
    #[must_use]
    pub fn with_replay_folder(mut self, folder: Option<String>) -> Self {
        self.replay_folder = folder;
        self
    }

    /// The same, carrying the *day before* choice through.
    ///
    /// Threaded like the folder above and for the same reason: it is a
    /// standing choice read off disk, not something the live window describes.
    /// `None` is "never chosen" and stays that way — a capture must not
    /// materialise today's default into the file, or tomorrow's default could
    /// never reach a trader who simply never touched the tick.
    #[must_use]
    pub fn with_replay_day_before(mut self, enabled: Option<bool>) -> Self {
        self.replay_day_before = enabled;
        self
    }

    /// The same, carrying the starred tools through.
    ///
    /// Threaded like the folder above and for the same reason: a capture of
    /// the live window describes panes, and the rail's pinned section is not
    /// one of them — it outlives every arrangement the trader opens.
    #[must_use]
    pub fn with_favorites(mut self, favorites: Vec<String>) -> Self {
        self.favorite_tools = favorites;
        self
    }

    /// The same, carrying `saved` bookmarks through.
    ///
    /// A separate constructor rather than a sixth parameter on the one above:
    /// every caller that captures the live window has no bookmarks to give
    /// (they come off disk, not off the screen), and threading an empty vec
    /// through all of them would only invite passing the wrong thing.
    #[must_use]
    pub fn with_saved(mut self, saved: Vec<NamedArrangement>) -> Self {
        self.saved = saved;
        self
    }

    /// The same, carrying the parked tabs through: like bookmarks, they come
    /// off disk, not off the screen.
    #[must_use]
    pub fn with_parked(mut self, parked: Vec<SavedTab>) -> Self {
        self.parked = parked;
        self
    }

    /// Whether this workspace has a cockpit to restore at all.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    /// The market a restored workspace opens its first tab on, if it has one.
    ///
    /// The startup market is decided before the app exists — the window's
    /// first feed is spawned by `main` — so this is read there and the rest of
    /// the workspace is applied by the app. One loader, two readers, both
    /// read-only and both at startup.
    #[must_use]
    pub fn first_market(&self) -> Option<(&str, &str)> {
        self.tabs
            .first()
            .map(|tab| (tab.feed.as_str(), tab.symbol.as_str()))
    }
}

#[cfg(test)]
#[path = "workspace_document_tests.rs"]
mod workspace_document_tests;
