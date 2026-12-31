//! Every asset's bubble settings while the app runs, and each view's binding
//! to the asset it shows.
//!
//! One [`AssetBubblesStore`] per app, shared by every view: an edit filed by
//! one tab reaches every other tab on the same asset ([`AssetBinding::adoption`]).
//! Written once per change, never per frame; a failed write backs off. The
//! document and its I/O are [`crate::bubble_assets`]. Wheeling or dragging the
//! tape moves the view, not the asset: the lane is filed only when set on
//! purpose. With an asset's "Save changes" switch off, changes stay on their
//! screen for the session, never filed. Launch hooks are never filed ([`RunHold`]).

use crate::StoreError;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::rc::Rc;

use quantick_orderflow::{HeatmapConfig, LaneWindow};

use crate::bubble_assets::{self, AssetBubbles, AssetBubblesFile, AssetSource};
use crate::bubble_presets::{BubblePreset, BubblePresetFile, shipped};
use crate::config::{AppConfig, BubbleAsset};
use crate::removed_looks::{self, RETIRED_LOOK, is_removed_look, is_venue_look, venue_look};

mod replacement;

#[cfg(test)]
#[path = "asset_mode_tests.rs"]
mod asset_mode_tests;

pub type SharedAssetBubbles = Rc<RefCell<AssetBubblesStore>>;

/// `store` migrated for `config`, before any view binds.
#[must_use]
pub fn open_asset_bubbles(store: &SharedAssetBubbles, config: &AppConfig) -> SharedAssetBubbles {
    store.borrow_mut().migrate_identities(config);
    Rc::clone(store)
}

/// The most flushes (frames) a failing disk waits between two write
/// attempts; the wait doubles from one up to this.
pub const MAX_WRITE_BACKOFF: u32 = 512;

/// Every asset's own bubble settings, in memory, and whether the file holds
/// them.
#[derive(Debug, Default)]
pub struct AssetBubblesStore {
    /// `None` keeps the store in memory only.
    path: Option<PathBuf>,
    file: AssetBubblesFile,
    /// While set the file is never written over; every asset reports unsaved.
    unreadable: Option<String>,
    /// What the file on disk still holds that a write would drop.
    removed: bubble_assets::Removed,
    unwritten: BTreeSet<String>,
    pending: bool,
    /// Flushes left before retrying a failed write, and the doubling wait.
    retry_in: u32,
    backoff: u32,
    write_error: Option<String>,
    /// Counts changes; an asset's revision is the count at its last one.
    changes: u64,
    /// The count at the last reload, which changed every asset at once.
    reloaded_at: u64,
    revisions: BTreeMap<String, u64>,
    /// The presets file a view last reloaded; other views take it at sync.
    presets: Option<BubblePresetFile>,
    presets_revision: u64,
}

impl AssetBubblesStore {
    /// Carry each look a config asset mode re-keyed
    /// ([`AppConfig::moved_asset_keys`]) to its new key, once per move, before
    /// any view binds. Copies only where the new key holds neither a look nor
    /// a save-off switch. A move is settled the first time it is read
    /// ([`AssetBubblesFile::moved_keys`]): a look cleared later is never back.
    pub fn migrate_identities(&mut self, config: &AppConfig) {
        // Snapshot all old keys first: one venue's migration must not become
        // another venue's legacy input.
        let migrations: Vec<_> = config
            .moved_asset_keys()
            .into_iter()
            .filter(|(key, _)| !self.file.moved_keys.contains(key))
            .map(|(key, legacy)| {
                let look = self.file.get(&legacy).cloned();
                let saving_off = !self.file.saves_changes(&legacy);
                (key, legacy, look, saving_off)
            })
            .collect();
        for (key, legacy, look, saving_off) in migrations {
            // Settled now, carried or not: the old key may stay another asset's.
            self.file.moved_keys.insert(key.clone());
            let kept = self.file.get(&key).is_some() || !self.file.saves_changes(&key);
            if kept || (look.is_none() && !saving_off) {
                continue;
            }
            tracing::info!(target: "quantick::app", schema_version = 1_u8,
                event_code = "ASSET_BUBBLES_KEY_MOVED", asset = key.as_str(),
                from = legacy.as_str(), look = look.is_some(), save_changes_off = saving_off,
                action = "copy_settings_to_the_mode_key",
                "a config asset mode moved the asset's bubble settings to a new key; copied once per move");
            if let Some(saved) = self.removed.looks.get(&legacy).cloned() {
                self.removed.looks.insert(key.clone(), saved);
            }
            if let Some(settings) = look {
                self.file.assets.insert(key.clone(), settings);
            }
            if saving_off {
                self.file.save_changes_off.insert(key.clone());
            }
            self.unwritten.insert(key);
            self.pending = true;
        }
        self.replace_removed_looks(config);
    }

    /// Move each asset whose saved look, or a drawing it asks for, was removed
    /// to its venue's kept look, keeping what is the trader's. Once: neither
    /// the name nor the ask outlives the move.
    fn replace_removed_looks(&mut self, config: &AppConfig) {
        for (key, settings) in &mut self.file.assets {
            let saved = self.removed.looks.remove(key).unwrap_or_default();
            let look = replacement::replacement(config, key, &settings.look, &saved);
            let Some(look) = look else {
                continue;
            };
            settings.look = look;
            self.unwritten.insert(key.clone());
            self.pending = true;
        }
    }

    /// Read the store at `path`; a missing file is an empty store.
    #[must_use]
    pub fn load(path: PathBuf) -> Self {
        let mut store = Self {
            path: Some(path),
            ..Self::default()
        };
        store.read();
        store
    }

    #[must_use]
    pub fn shared(self) -> SharedAssetBubbles {
        Rc::new(RefCell::new(self))
    }

    /// Read the file again (a workspace import wrote it), migrate it, and make
    /// every view adopt from it. What memory held unsaved gives way.
    pub fn reload(&mut self, config: &AppConfig) {
        self.read();
        self.migrate_identities(config);
        self.changes += 1;
        self.reloaded_at = self.changes;
    }

    fn read(&mut self) {
        let Some(path) = &self.path else {
            return;
        };
        let (file, unreadable, removed) = bubble_assets::load_with_removed(path);
        if let Some(error) = &unreadable {
            tracing::error!(target: "quantick::app", schema_version = 1_u8,
                event_code = "BUBBLE_ASSETS_UNREADABLE", error = %error,
                action = "keep_edits_in_memory_only", "bubble asset settings could not be read");
        }
        self.file = file;
        self.unreadable = unreadable;
        self.removed = removed;
        self.unwritten.clear();
        self.pending = false;
        (self.retry_in, self.backoff) = (0, 0);
        self.write_error = None;
    }

    #[must_use]
    pub fn get(&self, key: &str) -> Option<&AssetBubbles> {
        self.file.get(key)
    }

    #[must_use]
    pub fn saves_changes(&self, key: &str) -> bool {
        self.file.saves_changes(key)
    }

    /// Switch saving `key`'s changes, written like a change. On moves the
    /// asset's revision, so every view drops what it held unsaved. Reports
    /// whether the switch moved.
    pub fn set_save_changes(&mut self, key: &str, on: bool) -> bool {
        if !self.file.set_save_changes(key, on) {
            return false;
        }
        self.changes += 1;
        if on {
            self.revisions.insert(key.to_owned(), self.changes);
        }
        self.unwritten.insert(key.to_owned());
        self.pending = true;
        tracing::info!(target: "quantick::app", schema_version = 1_u8,
            event_code = "ASSET_BUBBLES_SAVE_SWITCHED", asset = key, on,
            action = if on { "file_the_screen" } else { "keep_changes_on_screen_only" },
            "saving bubble changes for the asset switched");
        true
    }

    fn revision(&self, key: &str) -> u64 {
        self.revisions
            .get(key)
            .copied()
            .unwrap_or(0)
            .max(self.reloaded_at)
    }

    /// Store `current` as `key`'s settings, or forget the entry when it is
    /// `declared`. Reports whether the store changed.
    pub fn record(&mut self, key: &str, current: &AssetBubbles, declared: &AssetBubbles) -> bool {
        if !self.file.record(key, current, declared) {
            return false;
        }
        self.changes += 1;
        self.revisions.insert(key.to_owned(), self.changes);
        self.unwritten.insert(key.to_owned());
        self.pending = true;
        true
    }

    /// Write the change waiting: `None` when none waited or a failed write is
    /// backing off (1, 2, 4 … [`MAX_WRITE_BACKOFF`] flushes), else the outcome.
    /// An unreadable file or a memory-only store is never retried.
    pub fn flush(&mut self) -> Option<Result<(), StoreError>> {
        if !self.pending {
            return None;
        }
        if self.retry_in > 0 {
            self.retry_in -= 1;
            return None;
        }
        Some(self.write())
    }

    /// Write now, backoff or not (a workspace export reads the file next).
    /// Returns why the file still lacks some asset's settings.
    pub fn write_now(&mut self) -> Option<String> {
        if self.pending {
            let _ = self.write();
        }
        self.unsaved_any()
    }

    fn write(&mut self) -> Result<(), StoreError> {
        let result = match (&self.unreadable, &self.path) {
            (Some(error), _) => Err(StoreError::invalid(format!(
                "not written over an unreadable store — {error}"
            ))),
            (None, None) => Err(StoreError::invalid("kept in memory only")),
            (None, Some(path)) => {
                let kept = if self.removed.drops {
                    removed_looks::back_up(path, bubble_assets::holds_removed)
                } else {
                    Ok(())
                };
                kept.and_then(|()| bubble_assets::save_to(path, &self.file))
            }
        };
        match &result {
            Ok(()) => {
                self.removed.drops = false;
                self.unwritten.clear();
                self.pending = false;
                self.backoff = 0;
                self.write_error = None;
            }
            Err(error) => {
                tracing::warn!(target: "quantick::app", schema_version = 1_u8,
                    event_code = "BUBBLE_ASSETS_NOT_SAVED", error = %error,
                    action = "keep_settings_in_memory_only",
                    "bubble asset settings could not be saved");
                self.write_error = Some(error.to_string());
                if self.unreadable.is_some() || self.path.is_none() {
                    self.pending = false;
                } else {
                    self.backoff = self.backoff.saturating_mul(2).clamp(1, MAX_WRITE_BACKOFF);
                    self.retry_in = self.backoff;
                }
            }
        }
        result
    }

    /// Why the file does not hold `key`'s settings as memory has them;
    /// `None` when it does. Another asset's failed write is not this one's.
    #[must_use]
    pub fn unsaved(&self, key: &str) -> Option<String> {
        if let Some(error) = &self.unreadable {
            return Some(format!("store unreadable — {error}"));
        }
        self.unwritten.contains(key).then(|| {
            self.write_error
                .clone()
                .unwrap_or_else(|| "not written yet".to_owned())
        })
    }

    /// Why the file does not hold every asset's settings.
    #[must_use]
    pub fn unsaved_any(&self) -> Option<String> {
        if let Some(error) = &self.unreadable {
            return Some(format!("store unreadable — {error}"));
        }
        let keys = self
            .unwritten
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>();
        (!keys.is_empty()).then(|| {
            let why = self.write_error.as_deref().unwrap_or("not written yet");
            format!("{} — {why}", keys.join(", "))
        })
    }
}

/// One view's binding to the asset it shows.
#[derive(Debug)]
pub struct AssetBinding {
    store: SharedAssetBubbles,
    asset: BubbleAsset,
    /// The shipped look of the asset's venue.
    venue: String,
    candle_default: bool,
    /// Every preset name some asset opens on, from the feed config.
    opening_presets: BTreeSet<String>,
    /// The preset names this asset's own feed declares.
    feed_presets: BTreeSet<String>,
    declared_source: AssetSource,
    declared: AssetBubbles,
    filed: AssetBubbles,
    /// The asset's store revision when this view last filed or adopted.
    seen: u64,
    presets_seen: u64,
    edited: bool,
    /// The lane's width or window was set on purpose since the last filing.
    lane_set: bool,
    /// What differs from `filed` while saving is off: held here, never filed.
    held: Option<AssetBubbles>,
    /// Saving came on here while the store was newer than this view saw:
    /// the screen gives way at the next adoption, nothing filed before.
    gives_way: bool,
}

/// What a view wears when another view filed for its asset, or a reload
/// brought the asset's settings ([`AssetBinding::adoption`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Adoption {
    pub settings: AssetBubbles,
    pub lane_moved: bool,
    /// Changes this view held with saving off are gone; tell the trader.
    pub dropped: bool,
}

impl Adoption {
    #[must_use]
    pub fn notice(&self) -> Option<String> {
        self.dropped
            .then(|| "changes held on this tab were dropped for the saved ones".to_owned())
    }
}

/// What switching "Save changes for this asset" did to the switching view's
/// screen ([`AssetBinding::set_save_changes`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveSwitch {
    Unmoved,
    /// Switched off: later changes are held on this screen.
    Off,
    /// Switched on: this screen is filed next and every other view wears it.
    ScreenStored,
    /// Switched on while the store was newer than this view saw: the screen
    /// gives way to the stored settings, nothing of it filed.
    StoredTaken,
}

impl SaveSwitch {
    #[must_use]
    pub fn moved(self) -> bool {
        self != Self::Unmoved
    }

    #[must_use]
    pub fn status(self) -> Option<&'static str> {
        match self {
            Self::Unmoved => None,
            Self::Off => Some("changes for this asset are kept for this session only"),
            Self::ScreenStored => Some("changes for this asset are saved again"),
            Self::StoredTaken => Some(
                "changes for this asset are saved again · this tab took the saved settings, \
                 changed elsewhere meanwhile",
            ),
        }
    }
}

/// What launch hooks hold on a view for one run (tape window, bubbles
/// switch): worn on every asset the view shows, never filed. Empty outside a
/// capture run.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct RunHold {
    pub window: Option<LaneWindow>,
    pub bubbles: Option<bool>,
}

impl RunHold {
    /// Hold what `hold` adds, then wear everything held on `config`.
    pub fn add(&mut self, hold: impl FnOnce(&mut Self), config: &mut HeatmapConfig) {
        hold(self);
        self.wear(config);
    }

    pub fn wear(&self, config: &mut HeatmapConfig) {
        if let Some(window) = self.window {
            config.live_lane.window = window;
            config.live_lane.window.sanitize();
        }
        if let Some(on) = self.bubbles {
            config.show_aggressions = on;
        }
    }

    /// A bubbles switch the trader set is theirs from now on, no longer held.
    pub fn release(&mut self, before: &HeatmapConfig, after: &HeatmapConfig) {
        if before.show_aggressions != after.show_aggressions {
            self.bubbles = None;
        }
    }

    /// The bubbles switch to file for a screen showing `shown`: while a
    /// hook holds it, what `binding` last filed or held instead.
    #[must_use]
    pub fn filed(&self, shown: bool, binding: Option<&AssetBinding>) -> bool {
        match (self.bubbles, binding) {
            (Some(_), Some(binding)) => binding.on_screen().bubbles,
            _ => shown,
        }
    }
}

/// The workspace export report's caveat: settings the file lacks (`unsaved`,
/// from [`AssetBubblesStore::write_now`]) and changes `views` hold with
/// saving off. Empty when the bundle holds everything.
pub fn export_caveat<'a>(
    unsaved: Option<String>,
    views: impl Iterator<Item = &'a AssetBinding>,
) -> String {
    let held = views.filter(|view| view.holds_unsaved());
    let held: BTreeSet<&str> = held.map(AssetBinding::key).collect();
    let mut caveat = unsaved.map_or_else(String::new, |why| {
        format!("; bubble settings per asset as last saved, not as on screen ({why})")
    });
    if !held.is_empty() {
        let held = held.into_iter().collect::<Vec<_>>().join(", ");
        caveat += &format!("; not included: changes held with saving off for {held}");
    }
    caveat
}

impl AssetBinding {
    /// Bind to the asset `symbol` belongs to in a tab on `feed_id`
    /// ([`AppConfig::bubble_asset`]). Settings: stored, else declared preset,
    /// else the presets file's active look, else the shipped one (the venue's
    /// where the active one was removed). An unknown
    /// declared name is logged and falls through: a typo must not restyle.
    #[must_use]
    pub fn bind(
        store: SharedAssetBubbles,
        config: &AppConfig,
        (feed_id, symbol): (&str, &str),
        presets: &BubblePresetFile,
        candle_default: bool,
    ) -> (Self, AssetBubbles) {
        let asset = config.bubble_asset(feed_id, symbol);
        if let Some(name) = asset
            .preset
            .as_deref()
            .filter(|&name| name != RETIRED_LOOK && presets.get(name).is_none())
        {
            tracing::warn!(target: "quantick::app", schema_version = 1_u8,
                event_code = "FEED_BUBBLE_PRESET_UNKNOWN", symbol, preset = name,
                action = "use_default_look",
                "feed declares a bubble preset that is not in the presets file; ignoring");
        }
        let venue = (config.manifest_saved_under(&asset.key)).or_else(|| {
            config
                .feed(feed_id)
                .map(crate::config::FeedConfig::manifest)
        });
        let venue = venue_look(venue);
        let (settings, seen, presets_seen, (declared_source, declared)) = {
            let shared = store.borrow();
            let declared = baseline((&asset, venue), &shared, presets, candle_default);
            let settings = shared.get(&asset.key).unwrap_or(&declared.1).clone();
            (
                settings,
                shared.revision(&asset.key),
                shared.presets_revision,
                declared,
            )
        };
        let binding = Self {
            store,
            asset,
            venue: venue.to_owned(),
            candle_default,
            opening_presets: config.opening_bubble_presets(),
            feed_presets: config.feed_bubble_presets(feed_id),
            declared_source,
            declared,
            filed: settings.clone(),
            seen,
            presets_seen,
            edited: false,
            lane_set: false,
            held: None,
            gives_way: false,
        };
        tracing::info!(target: "quantick::app", schema_version = 1_u8,
            event_code = "ASSET_BUBBLES_APPLIED", symbol, asset = binding.key(),
            source = binding.source().as_str(), preset = settings.look.name.as_str(),
            action = "apply_asset_settings", "bubble settings of the asset on screen applied");
        (binding, settings)
    }

    #[must_use]
    pub fn key(&self) -> &str {
        &self.asset.key
    }

    /// Whether the look `name` is this asset's venue's to pick: the asset
    /// opens on it, its own feed declares it, or no feed does. A feed
    /// declaring none offers every look.
    #[must_use]
    pub fn offers(&self, name: &str) -> bool {
        self.asset.preset.as_deref() == Some(name)
            || self.feed_presets.is_empty()
            || self.feed_presets.contains(name)
            || !self.opening_presets.contains(name)
    }

    /// Whether this asset's own feed declares the look `name`.
    #[must_use]
    pub fn declares(&self, name: &str) -> bool {
        self.feed_presets.contains(name)
    }

    /// The look the panel's reset restores. A declared preset that ships is
    /// taken from [`crate::bubble_presets::embedded`], never from `presets`,
    /// where that name may have been saved over; otherwise `presets` decides.
    #[must_use]
    pub fn factory_look(&self, presets: &BubblePresetFile) -> BubblePreset {
        let shipped = shipped();
        let name = self.asset.preset.as_deref();
        let source = if name.is_some_and(|name| shipped.get(name).is_some()) {
            shipped
        } else {
            presets
        };
        declared((&self.asset, &self.venue), source, self.candle_default)
            .1
            .look
    }

    #[must_use]
    pub fn mode(&self) -> Option<&crate::config::AssetMode> {
        self.asset.mode.as_ref()
    }

    #[must_use]
    pub fn quantity_unit(&self) -> Option<&str> {
        self.mode().map(|mode| mode.quantity_unit.as_str())
    }

    #[must_use]
    pub fn store(&self) -> &SharedAssetBubbles {
        &self.store
    }

    #[must_use]
    pub fn source(&self) -> AssetSource {
        if self.store.borrow().get(&self.asset.key).is_some() {
            AssetSource::Stored
        } else {
            self.declared_source
        }
    }

    /// Why the file does not hold the settings on screen: the store's own
    /// failure first, then a change not filed yet or held with saving off.
    #[must_use]
    pub fn unsaved(&self) -> Option<String> {
        let screen = if self.holds_unsaved() {
            Some(format!(
                "saving is off for {} — the changes on screen last this session only",
                self.asset.key
            ))
        } else {
            (self.edited || self.held.is_some())
                .then(|| "changed on screen, not filed yet".to_owned())
        };
        match (self.store.borrow().unsaved(&self.asset.key), screen) {
            (Some(store), Some(screen)) => Some(format!("{store}; {screen}")),
            (store, screen) => store.or(screen),
        }
    }

    /// What the asset's "Save changes" switch does, on and off.
    #[must_use]
    pub fn save_switch_words(&self) -> String {
        format!(
            "On: a change here is saved for {key} alone and shown in every tab on {key}. \
             Off: a change stays on this tab for this session only — not saved, not shown \
             in other tabs; another market and back, or a restart, brings back what is \
             saved. Back on, what this tab shows is saved for {key} — unless another tab \
             or an import changed what is saved meanwhile: then this tab shows that.",
            key = self.key()
        )
    }

    /// Whose settings these are and where they came from, with why they are
    /// not saved when they are not.
    #[must_use]
    pub fn kept_words(&self) -> String {
        let saved = self
            .unsaved()
            .map_or_else(String::new, |why| format!(" — not saved: {why}"));
        format!(
            "settings kept for asset {} only ({}){saved}",
            self.key(),
            self.source().as_str()
        )
    }

    /// Whether this view shows changes held with saving off (no file, no export).
    #[must_use]
    pub fn holds_unsaved(&self) -> bool {
        !self.saves_changes() && (self.edited || self.held.is_some())
    }

    #[must_use]
    pub fn filed(&self) -> &AssetBubbles {
        &self.filed
    }

    /// What this view showed at its last filing: held, else filed.
    #[must_use]
    pub fn on_screen(&self) -> &AssetBubbles {
        self.held.as_ref().unwrap_or(&self.filed)
    }

    /// The asset's "Save changes" switch, the same in every tab on it.
    #[must_use]
    pub fn saves_changes(&self) -> bool {
        self.store.borrow().saves_changes(&self.asset.key)
    }

    /// Switch saving the asset's changes. On, this screen is filed next and
    /// every other view wears it, unless the store moved since this view
    /// looked: then this view wears the store instead ([`Self::adoption`]).
    pub fn set_save_changes(&mut self, on: bool) -> SaveSwitch {
        let mut store = self.store.borrow_mut();
        let behind = store.revision(&self.asset.key) != self.seen;
        if !store.set_save_changes(&self.asset.key, on) {
            return SaveSwitch::Unmoved;
        }
        if !on {
            return SaveSwitch::Off;
        }
        if behind {
            self.gives_way = true;
            return SaveSwitch::StoredTaken;
        }
        self.seen = store.revision(&self.asset.key);
        self.edited = true;
        SaveSwitch::ScreenStored
    }

    /// A setting changed (panel, menu, control call, layer switch), never a
    /// gesture. Does not file the lane; see [`Self::note_lane_set`].
    pub fn note_edit(&mut self) {
        self.edited = true;
    }

    /// The lane's width or window was set on purpose, even to the value on
    /// screen: the next filing keeps the lane as shown.
    pub fn note_lane_set(&mut self) {
        self.edited = true;
        self.lane_set = true;
    }

    #[must_use]
    pub fn lane_set_pending(&self) -> bool {
        self.lane_set
    }

    #[must_use]
    pub fn edited(&self) -> bool {
        self.edited
    }

    /// File `current` for the asset; reports whether the store changed. The
    /// lane stays as filed (or held) unless set on purpose since. With saving
    /// off nothing is filed: what differs is held ([`Self::on_screen`]).
    pub fn file(&mut self, mut current: AssetBubbles) -> bool {
        if !self.lane_set {
            let shown = &self.on_screen().look.live_lane;
            current.look.live_lane.window = shown.window;
            current.look.live_lane.width_share = shown.width_share;
        }
        self.edited = false;
        self.lane_set = false;
        if !self.saves_changes() {
            self.held = (current != self.filed).then_some(current);
            return false;
        }
        let mut store = self.store.borrow_mut();
        let key = self.asset.key.as_str();
        if self.gives_way || store.reloaded_at > self.seen {
            // The store is newer (import, or saving on behind another tab's
            // filing); the adoption that follows puts it on screen.
            let by = if self.gives_way { "store" } else { "import" };
            tracing::warn!(target: "quantick::app", schema_version = 1_u8,
                event_code = "ASSET_BUBBLES_EDIT_SUPERSEDED", asset = key, by,
                action = "adopt_stored_settings",
                "an unfiled bubble edit gives way to the asset's stored settings");
            return false;
        }
        self.held = None;
        if current == self.filed {
            return false;
        }
        if store.revision(key) != self.seen {
            tracing::warn!(target: "quantick::app", schema_version = 1_u8,
                event_code = "ASSET_BUBBLES_EDIT_SUPERSEDED", asset = key, by = "this_view",
                action = "last_writer_wins",
                "another tab's bubble edit on this asset is replaced by this tab's newer one");
        }
        let changed = store.record(key, &current, &self.declared);
        self.seen = store.revision(&self.asset.key);
        drop(store);
        self.filed = current;
        changed
    }

    /// The settings another view filed (or a reload brought) since this one
    /// last looked; unfiled and held changes here give way to them.
    pub fn adoption(&mut self) -> Option<Adoption> {
        let store = self.store.borrow();
        let revision = store.revision(&self.asset.key);
        if revision == self.seen {
            return None;
        }
        let settings = store.get(&self.asset.key).unwrap_or(&self.declared).clone();
        drop(store);
        let lane_moved = lane_moved(self.on_screen(), &settings);
        let dropped = self.held.take().is_some_and(|held| held != settings);
        if dropped {
            tracing::warn!(target: "quantick::app", schema_version = 1_u8,
                event_code = "ASSET_BUBBLES_HELD_DROPPED", asset = self.asset.key.as_str(),
                action = "wear_stored_settings",
                "bubble changes a tab held with saving off gave way to the asset's stored settings");
        }
        self.seen = revision;
        self.edited = false;
        self.lane_set = false;
        self.gives_way = false;
        self.filed = settings.clone();
        Some(Adoption {
            settings,
            lane_moved,
            dropped,
        })
    }

    /// Hand `presets`, reloaded here, to every other view at its next sync.
    pub fn publish_presets(&mut self, presets: &BubblePresetFile) {
        let mut store = self.store.borrow_mut();
        store.presets = Some(presets.clone());
        store.presets_revision += 1;
        self.presets_seen = store.presets_revision;
    }

    /// The presets file another view reloaded since this one last looked.
    pub fn take_reloaded_presets(&mut self) -> Option<BubblePresetFile> {
        let store = self.store.borrow();
        if store.presets_revision == self.presets_seen {
            return None;
        }
        self.presets_seen = store.presets_revision;
        store.presets.clone()
    }

    /// Re-read the declared look from `presets`. Returns it, with whether it
    /// moves the lane, only when the asset was untuned (nothing stored,
    /// edited or held), for the view to put on screen.
    pub fn refresh_declared(&mut self, presets: &BubblePresetFile) -> Option<(AssetBubbles, bool)> {
        let untuned = !self.edited
            && self.held.is_none()
            && self.store.borrow().get(&self.asset.key).is_none();
        (self.declared_source, self.declared) = baseline(
            (&self.asset, &self.venue),
            &self.store.borrow(),
            presets,
            self.candle_default,
        );
        untuned.then(|| {
            let moved = lane_moved(&self.filed, &self.declared);
            self.filed = self.declared.clone();
            (self.declared.clone(), moved)
        })
    }

    /// Why saving as `name` is refused: some asset opens on it (`active`, its
    /// venue's look where that one was removed, or feed-declared), and overwriting it would restyle every one of them.
    #[must_use]
    pub fn refuses_preset_name(&self, name: &str, presets: &BubblePresetFile) -> Option<String> {
        let by_venue = is_removed_look(&presets.active) && is_venue_look(name);
        (by_venue || name == presets.active || self.opening_presets.contains(name)).then(|| {
            format!(
                "'{name}' is a look other assets open on; save under another name — \
                 {}'s own settings are kept for it already",
                self.asset.key
            )
        })
    }
}

fn lane_moved(from: &AssetBubbles, to: &AssetBubbles) -> bool {
    let (was, is) = (&from.look.live_lane, &to.look.live_lane);
    was.window != is.window || was.width_share != is.width_share
}

/// What `asset` opens on with no entry of its own: a stored family entry
/// naming its key (`WIN*` for `WINZ26`, the longest first), else its declared
/// look. A contract the config resolves to itself still wears the family the
/// trader tuned, and an edit there starts from it.
fn baseline(
    (asset, venue): (&BubbleAsset, &str),
    store: &AssetBubblesStore,
    presets: &BubblePresetFile,
    candle_default: bool,
) -> (AssetSource, AssetBubbles) {
    let family = crate::config::declared(&store.file.assets, &asset.key)
        .filter(|(key, _)| **key != asset.key)
        .map(|(_, family)| family.clone());
    let Some(mut settings) = family else {
        return declared((asset, venue), presets, candle_default);
    };
    if asset.mode.is_none() {
        settings.look.tick_bubbles = None;
    }
    (AssetSource::Stored, settings)
}

/// The look `asset`, on a venue whose shipped look is `venue`, opens on, and
/// where it comes from.
fn declared(
    (asset, venue): (&BubbleAsset, &str),
    presets: &BubblePresetFile,
    candle_default: bool,
) -> (AssetSource, AssetBubbles) {
    let named = asset.preset.as_deref().and_then(|name| presets.get(name));
    let (source, preset) = match named {
        Some(preset) => (AssetSource::Declared, preset.clone()),
        None => (AssetSource::Default, presets.opening_on(venue)),
    };
    let mut settings = AssetBubbles::declared(&preset, candle_default);
    if asset.mode.is_none() {
        // Tick spheres only where the config switches the asset's mode on.
        settings.look.tick_bubbles = None;
    }
    (source, settings)
}

#[cfg(test)]
#[path = "bubble_asset_store_save_tests.rs"]
mod bubble_asset_store_save_tests;
#[cfg(test)]
#[path = "bubble_asset_store_tests.rs"]
pub(crate) mod bubble_asset_store_tests;

#[cfg(test)]
#[path = "bubble_palette_tests.rs"]
mod bubble_palette_tests;
