//! Market settings persistence and the one-way move of drawings out of layouts.
use crate::StoreError;
use crate::error::report_unsaved;
use crate::layouts;
use crate::store_writer::StoreWriter;
use crate::versioned_store;
pub use quantick_workspace::drawing_identity::TargetResolveError;
use quantick_workspace::layout_commit::LayoutSave;
use quantick_workspace::layout_document::LayoutBook;
use quantick_workspace::layout_store::LayoutStore;
use quantick_workspace::market_settings::{AbsorbReport, FORMAT_VERSION, SettingsError, to_text};
pub use quantick_workspace::market_settings::{DrawingKey, MARKET_SETTINGS_FILE};
pub use quantick_workspace::market_settings::{MarketSettings, parse_settings};
use quantick_workspace::market_settings_store::AssetResolver;
pub use quantick_workspace::market_settings_store::MarketSettingsStore;
use quantick_workspace::write_refusal::guard_write;
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Beside `layouts.toml`: the file as it was before its drawings moved out.
/// Written once, never over.
const LAYOUTS_BACKUP_EXTENSION: &str = "toml.pre-market-settings";

/// The bundle section gate.
///
/// # Errors
/// The parser's reason when the document is invalid.
pub fn validate(text: &str) -> Result<(), StoreError> {
    parse_settings(text).map(|_| ()).map_err(StoreError::parse)
}

/// What [`open`] left behind, for the two stores' commit policies.
#[derive(Debug)]
pub struct Opened {
    pub settings: MarketSettings,
    /// This session's market settings must not replace the file.
    pub blocked: bool,
    /// This session's layouts must not replace the file: it still holds the
    /// only copy of some drawings (market store or backup failed).
    pub layouts_blocked: bool,
    pub report: AbsorbReport,
}

/// Read the file. A refused file is set aside as `.unreadable-N`
/// ([`crate::versioned_store`]); `Err` means that failed too, and the session
/// must never save over it.
pub(crate) fn load(path: &Path) -> Result<MarketSettings, ()> {
    let parse = |text: &str| {
        parse_settings(text).map_err(|error| match error {
            SettingsError::Version(found) => {
                versioned_store::Unusable::of_version(found, FORMAT_VERSION)
            }
            error => versioned_store::Unusable::Unreadable(error.to_string()),
        })
    };
    match versioned_store::open(path, "Market settings", parse) {
        versioned_store::Opened::Loaded(settings) => Ok(settings),
        versioned_store::Opened::Missing | versioned_store::Opened::SetAside(_) => {
            Ok(MarketSettings::default())
        }
        versioned_store::Opened::Refused => Err(()),
    }
}

/// Write the document durably (synced temp sibling + rename).
pub fn save(path: &Path, settings: &MarketSettings) -> Result<(), StoreError> {
    versioned_store::guard(path).map_err(StoreError::Io)?;
    let written = to_text(settings)
        .map_err(StoreError::parse)
        .and_then(|text| crate::atomic_write::atomic_write(path, text).map_err(StoreError::Io));
    report_unsaved(
        written,
        path,
        "MARKET_SETTINGS_WRITE_FAILED",
        "market_settings_not_saved",
    )
}

/// Read the market settings and move in whatever drawings `book` still holds.
pub fn open(
    path: &Path,
    layouts_path: &Path,
    book: &mut LayoutBook,
    asset: impl Fn(&str, &str) -> String,
) -> Opened {
    let (mut settings, blocked) = match load(path) {
        Ok(settings) => (settings, false),
        Err(()) => (MarketSettings::default(), true),
    };
    let (report, layouts_blocked) =
        migrate(&mut settings, blocked, path, layouts_path, book, asset);
    Opened {
        settings,
        blocked,
        layouts_blocked,
        report,
    }
}

/// The layouts and market store a cockpit opens with, legacy drawings already
/// moved to their markets. `blocked`: the book's load.
#[must_use]
pub fn open_layout_store(
    mut book: LayoutBook,
    layouts_path: PathBuf,
    blocked: bool,
    market_path: PathBuf,
    assets: AssetResolver,
) -> LayoutStore {
    let opened = open(&market_path, &layouts_path, &mut book, |venue, symbol| {
        assets(venue, symbol)
    });
    let market =
        MarketSettingsStore::new(opened.settings, market_path, opened.blocked).with_assets(assets);
    LayoutStore::new(book, layouts_path, blocked || opened.layouts_blocked).with_market(market)
}

/// Open the drawing and layout documents using the configured asset resolver.
#[must_use]
pub fn open_cockpit(
    config: crate::config::AppConfig,
    layouts_path: PathBuf,
    legacy_path: PathBuf,
    market_path: PathBuf,
) -> LayoutStore {
    let (book, blocked) = layouts::load_or_starter(&layouts_path, &legacy_path);
    let config = std::rc::Rc::new(config);
    let resolver = std::rc::Rc::clone(&config);
    let assets =
        std::rc::Rc::new(move |venue: &str, symbol: &str| resolver.market_asset(venue, symbol));
    let mut store = open_layout_store(book, layouts_path, blocked, market_path, assets);
    carry_families(store.market_mut(), &config);
    store
}

/// Bring what a market held into the asset family its feed declares now, before
/// any chart reads it. Written at once and whole, paused drawings included; a
/// write that fails is carried again at the next launch, its record with it.
fn carry_families(market: &mut MarketSettingsStore, config: &crate::config::AppConfig) {
    if market.is_blocked() {
        return;
    }
    let mut settings = market.settings().clone();
    let moved = settings.carry_families(|held| config.market_families_of(&held.venue, &held.asset));
    if moved == 0 {
        return;
    }
    let durable = save(market.path(), &settings).is_ok();
    tracing::info!(
        target: "quantick::app",
        schema_version = 1_u8,
        event_code = "MARKET_SETTINGS_FAMILIES_CARRIED",
        moved,
        durable,
        action = "copied_to_the_asset_family",
        "drawings and preferences copied to the asset family their market became"
    );
    market.set_settings(settings);
}

/// After a workspace import: take its market file, if any, then the legacy
/// drawings its book holds. Returns whether the layouts file must stay as is.
pub fn reload(
    market: &mut MarketSettingsStore,
    brought_market_file: bool,
    layouts_path: &Path,
    book: &mut LayoutBook,
) -> bool {
    let path = market.path().to_owned();
    let mut blocked = market.is_blocked();
    if brought_market_file {
        blocked = false;
        match load(&path) {
            Ok(settings) => market.set_settings(settings),
            Err(()) => blocked = true,
        }
        market.set_blocked(blocked);
    }
    let assets = market.assets();
    let (_, kept_back) = migrate(
        market.settings_mut(),
        blocked,
        &path,
        layouts_path,
        book,
        |venue, symbol| assets(venue, symbol),
    );
    kept_back
}

/// The frame's write: the layouts file and the market file, each once its own
/// debounce has settled. Drawing preferences and configuration gates are independent.
/// With a `writer` the frame waits for neither; a file still being written takes
/// no second write, so the edits made meanwhile go out together after it.
pub fn save_settled(store: &mut LayoutStore, writer: Option<&StoreWriter>, now: Instant) {
    if !store.is_writing() {
        let layouts = store.take_save(now);
        write_layouts(store, layouts, writer, now);
    }
    if !store.identities_reserved() || store.market().is_writing() {
        return;
    }
    let market = store.market_mut().take_save(now);
    act_on(store.market_mut(), market, writer, now);
}

/// Both files now, debounce or not (exit, before an export). Paused drawing
/// scopes keep their disk snapshot; a failed market write is owed from `now`.
pub fn flush(store: &mut LayoutStore, now: Instant) {
    store.finish_writes();
    let layouts = store.take_flush();
    write_layouts(store, layouts, None, now);
    if !store.identities_reserved() {
        return;
    }
    let market = store.market_mut().take_flush();
    act_on(store.market_mut(), market, None, now);
}

fn write_layouts(
    store: &mut LayoutStore,
    decision: LayoutSave,
    writer: Option<&StoreWriter>,
    now: Instant,
) {
    if decision != LayoutSave::Write {
        layouts::act_on(store.path(), store.book(), decision);
        return;
    }
    let document = store.persistence_document();
    if let Some(writer) = writer {
        let written = writer.write(store.path(), document, layouts::save);
        store.begin_write(written, now);
    } else if layouts::save(store.path(), &document).is_ok() {
        store.note_saved(document);
    } else {
        store.note_write_failed(now);
    }
}

/// Reserve layout identities before an immediate drawing write can name them.
///
/// # Errors
/// The identity catalogue could not be written; pending drawings stay owed.
pub fn reserve_layout_identities(store: &mut LayoutStore, now: Instant) -> Result<(), StoreError> {
    if store.identities_reserved() {
        return Ok(());
    }
    store.finish_write();
    let document = store.persistence_document();
    if !store.is_blocked() && layouts::save(store.path(), &document).is_ok() {
        store.note_saved(document);
        return Ok(());
    }
    store.note_write_failed(now);
    Err(StoreError::invalid(format!(
        "{} identities could not be written",
        store.path().display()
    )))
}

/// Explicit workspace Save commits the layout configuration independently of drawings.
///
/// # Errors
/// The layout file is blocked or the write failed.
pub fn commit_layouts(store: &mut LayoutStore) -> Result<bool, StoreError> {
    if store.is_blocked() {
        return Err(StoreError::invalid(format!(
            "{} could not be read at launch and is left untouched",
            store.path().display()
        )));
    }
    store.finish_write();
    let changed = store.configuration_changed();
    let document = store.commit_document();
    if layouts::save(store.path(), &document).is_err() {
        return Err(StoreError::invalid(format!(
            "{} could not be written",
            store.path().display()
        )));
    }
    store.note_saved(document);
    Ok(changed)
}

/// Read or change the drawing write preference through the same persistence owner.
///
/// # Errors
/// A requested preference could not reach the market file.
pub fn drawing_autosave(
    store: &mut LayoutStore,
    key: &DrawingKey,
    on: Option<bool>,
    now: Instant,
) -> Result<(bool, bool), StoreError> {
    if on.is_some() {
        reserve_layout_identities(store, now)?;
    }
    let market = store.market_mut();
    let changed = on.is_some_and(|on| market.set_drawing_autosave(key, on, now));
    if on.is_some() {
        commit_all(market)?;
    }
    Ok((market.drawing_autosave(key), changed))
}

/// Reuse a scope-compatible durable identity or issue one using host entropy.
///
/// # Errors
/// The existing identity belongs elsewhere, or fresh entropy is unavailable.
pub fn propose_identity(
    path: &Path,
    key: &DrawingKey,
    id: u64,
    existing: Option<quantick_workspace::drawing_identity::DurableDrawingRef>,
    entropy: impl FnOnce(&mut [u8]) -> Result<(), ()>,
) -> Result<
    quantick_workspace::drawing_identity::DurableDrawingRef,
    quantick_workspace::drawing_identity::TargetResolveError,
> {
    use quantick_workspace::drawing_identity::{self, TargetResolveError as Error};
    if let Some(identity) = existing {
        return drawing_identity::belongs_to(&identity, key)
            .then_some(identity)
            .ok_or(Error::SourceChanged);
    }
    let mut bytes = [0_u8; 32];
    entropy(&mut bytes).map_err(|()| Error::Unavailable)?;
    let entropy = bytes
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    drawing_identity::issue(&path.to_string_lossy(), key, id, &entropy)
        .map_err(|_| Error::Unavailable)
}

/// Commit and verify an exact durable identity before publishing an alert target.
///
/// # Errors
/// The drawing could not be persisted or its stored identity is ambiguous.
pub fn commit_identity(
    store: &mut LayoutStore,
    key: &DrawingKey,
    identity: &quantick_workspace::drawing_identity::DurableDrawingRef,
    now: Instant,
) -> Result<(), quantick_workspace::drawing_identity::TargetResolveError> {
    use quantick_workspace::drawing_identity::{self, TargetResolveError as Error};
    reserve_layout_identities(store, now).map_err(|error| Error::WriteFailed(error.to_string()))?;
    let market = store.market_mut();
    commit(market, std::slice::from_ref(key))
        .map_err(|error| Error::WriteFailed(error.to_string()))?;
    let text = std::fs::read_to_string(market.path())
        .map_err(|error| Error::WriteFailed(error.to_string()))?;
    let document = parse_settings(&text).map_err(|error| Error::WriteFailed(error.to_string()))?;
    drawing_identity::resolve(
        identity,
        document
            .drawings(key)
            .iter()
            .filter_map(|item| item.durable_identity.as_ref()),
    )
    .map(|_| ())
    .map_err(|_| Error::Ambiguous)
}

/// Claim legacy ownership only when the complete workspace catalogue proves it.
pub fn migrate_workspace_scopes(
    store: &mut LayoutStore,
    workspaces: &quantick_workspace::workspace_book::WorkspaceBook,
    now: Instant,
) {
    use quantick_workspace::market_settings::DrawingScope;
    if workspaces.is_unused() {
        // First-run seeding can still add owners; Default alone proves nothing.
        return;
    }
    let legacy: Vec<_> = store
        .market()
        .settings()
        .keys()
        .filter(|key| key.scope.is_none())
        .collect();
    if legacy.is_empty() {
        return;
    }
    let mut candidates = Vec::new();
    for row in workspaces.list() {
        let Some(workspace) = workspaces.workspace_id(&row.name) else {
            continue;
        };
        for layout in store.book().layouts() {
            for key in &legacy {
                candidates.push(key.clone().in_scope(DrawingScope {
                    workspace,
                    layout: layout.id,
                }));
            }
        }
    }
    let layouts = store.book().clone();
    if store
        .market_mut()
        .settings_mut()
        .migrate_scopes(&candidates, &layouts)
        > 0
    {
        store.market_mut().mark_changed(now);
    }
}

/// Commit specific enabled drawing scopes for durable alert publication; other
/// scopes keep their disk snapshots. `Ok(false)`: the file already held them.
///
/// # Errors
/// The store is blocked or the write failed; nothing reads as saved.
pub fn commit(market: &mut MarketSettingsStore, keys: &[DrawingKey]) -> Result<bool, StoreError> {
    market.finish_write();
    let Some(document) = market.commit_document(keys) else {
        return Ok(false);
    };
    write_committed(market, document)
}

/// Persist current preferences and every scope whose drawing autosave is enabled.
///
/// # Errors
/// As [`commit`].
pub fn commit_all(market: &mut MarketSettingsStore) -> Result<bool, StoreError> {
    market.finish_write();
    if !market.owes_write() {
        return Ok(false);
    }
    let document = market.persistence_document();
    write_committed(market, document)
}

fn write_committed(
    market: &mut MarketSettingsStore,
    document: MarketSettings,
) -> Result<bool, StoreError> {
    if market.is_blocked() {
        blocked(market);
        return Err(StoreError::invalid(format!(
            "{} could not be read at launch and is left untouched",
            market.path().display()
        )));
    }
    if save(market.path(), &document).is_err() {
        return Err(StoreError::invalid(format!(
            "{} could not be written",
            market.path().display()
        )));
    }
    market.note_saved(document);
    Ok(true)
}

/// Carry out the commit policy's decision; see [`crate::layouts::act_on`].
/// The baseline moves only once the write lands; a failed one is owed again a
/// quiet second after `now`. A `writer` takes the write off the caller.
fn act_on(
    market: &mut MarketSettingsStore,
    decision: LayoutSave,
    writer: Option<&StoreWriter>,
    now: Instant,
) {
    match decision {
        LayoutSave::Wait => {}
        LayoutSave::Write => {
            let document = market.persistence_document();
            if let Some(writer) = writer {
                let written = writer.write(market.path(), document, save);
                market.begin_write(written, now);
            } else if save(market.path(), &document).is_ok() {
                market.note_saved(document);
            } else {
                market.note_write_failed(now);
            }
        }
        LayoutSave::Blocked => blocked(market),
    }
}

fn blocked(market: &MarketSettingsStore) {
    tracing::warn!(
        target: "quantick::app",
        schema_version = 1_u8,
        event_code = "MARKET_SETTINGS_SAVE_BLOCKED",
        path = %market.path().display(),
        action = "file_left_untouched",
        "the market settings file could not be read at launch and was not set aside; this session's are not written over it"
    );
}

/// Move `book`'s drawings into `settings` in the only safe order: backup kept,
/// market store written, then layouts written without them. A crash between
/// the last two re-runs harmlessly ([`MarketSettings::absorb`] takes an entry
/// once). Returns the report and whether the layouts must stay as on disk.
pub fn migrate(
    settings: &mut MarketSettings,
    market_blocked: bool,
    path: &Path,
    layouts_path: &Path,
    book: &mut LayoutBook,
    asset: impl Fn(&str, &str) -> String,
) -> (AbsorbReport, bool) {
    if !book.has_legacy_drawings() {
        return (AbsorbReport::default(), false);
    }
    let report = settings.absorb(book, asset);
    let durable = !market_blocked
        && keep_old_layouts(layouts_path)
        && save(path, settings).is_ok()
        && layouts::save(layouts_path, book).is_ok();
    tracing::info!(
        target: "quantick::app",
        schema_version = 1_u8,
        event_code = "MARKET_SETTINGS_MIGRATED",
        moved = report.moved,
        already_held = report.already_held,
        durable,
        action = if durable { "drawings_moved_out_of_layouts" } else { "layouts_file_left_untouched" },
        "drawings moved from the layouts to their markets"
    );
    (report, !durable)
}

fn backup_path(layouts_path: &Path) -> PathBuf {
    layouts_path.with_extension(LAYOUTS_BACKUP_EXTENSION)
}

/// Whether the layouts file as it stands is safe to rewrite: its first copy is
/// on disk, or there is no file to lose.
fn keep_old_layouts(layouts_path: &Path) -> bool {
    let backup = backup_path(layouts_path);
    if guard_write(&backup).is_err() {
        return false;
    }
    if backup.exists() || !layouts_path.exists() {
        return true;
    }
    // The backup is trusted for existing, so it is only ever renamed into
    // place whole.
    let copied = std::fs::read(layouts_path)
        .and_then(|bytes| quantick_workspace::durable_file::replace(&backup, bytes));
    match copied {
        Ok(()) => true,
        Err(error) => {
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "MARKET_SETTINGS_BACKUP_FAILED",
                path = %backup.display(),
                %error,
                action = "layouts_file_left_untouched",
                "could not keep the layouts file before moving its drawings"
            );
            false
        }
    }
}

#[cfg(test)]
#[path = "market_settings_tests.rs"]
mod market_settings_tests;

#[cfg(test)]
#[path = "market_family_tests.rs"]
mod market_family_tests;
