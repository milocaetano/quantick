//! `ui-state.toml`: the workspace quantick reopens on (tabs, charts, bar rules,
//! dock, rail, timezone, window). Written by `window menu > Save desk` and, when
//! `window menu > Desk > Reopen last tabs on launch` is on (the default), at window
//! close. It owns only the arrangement no other store owns (one field, one file).
//!
//! Restoring is filtered, never trusted: a tab whose feed or symbol left the config
//! is parked, kept verbatim and reopened when it returns (see `restore`). Versioned TOML (`QUANTICK_UI_STATE`
//! overrides), temp file + rename; an older version is migrated ([`FORMAT`]); an
//! unreadable or unknown-version file is ignored *entirely*, since a
//! half-restored cockpit hides which half is missing, and is set aside under a
//! new name first (a newer build's is left in place) so no save overwrites it
//! (see [`crate::versioned_store`]).

use crate::StoreError;
use crate::error::report_unsaved;
use std::path::Path;

mod startup;
pub use crate::versioned_store::notice as set_aside_notice;
pub use crate::versioned_store::notices_line as set_aside_notices;
pub use startup::{Opening, flow_spec, plan_opening};

#[cfg(test)]
use serde::Serialize;

use crate::config::AppConfig;
#[cfg(test)]
use crate::config::DeclaredLayout;
use crate::versioned_store::{self, Format, Unusable};
use quantick_chart::state::BarConfiguration;
use quantick_engine::bar_registry::definitions::TIME;
use quantick_workspace::arrangement_document::SavedTab;
#[cfg(test)]
use quantick_workspace::workspace_document::NamedArrangement;
use quantick_workspace::workspace_document::{FORMAT_VERSION, Workspace};
// `control-wire` names these and does not depend on `quantick-workspace`.
pub use quantick_workspace::orderflow_panel::{AssetFolds, OrderFlowPanel, PanelSection};

/// The file's name inside the durable cockpit home; see `crate::home`.
pub const UI_STATE_FILE: &str = "ui-state.toml";

/// The keys in this file that describe *this installation* (recent files,
/// bookmarks, replay folder, autosave) rather than the arrangement, and so never
/// travel in a workspace bundle. See `crate::home::CockpitStore`.
pub const LOCAL_KEYS: &[&str] = &[
    "recent_workspaces",
    "saved",
    "replay_folder",
    "save_on_exit",
    "auto_save",
];

/// The saved workspace with every tab the live `config` can no longer open
/// parked, every parked tab it offers again reopened, and every out-of-range value
/// brought back inside its control's domain.
///
/// `clamp_split` is the divider's own clamp, handed in by the window that owns it,
/// so a hand-edited fraction lands exactly where a drag could have left it.
#[must_use]
pub fn restore(
    mut workspace: Workspace,
    config: &AppConfig,
    clamp_split: fn(f32) -> f32,
) -> Workspace {
    workspace.active_tab = filter_tabs(
        &mut workspace.tabs,
        &mut workspace.parked,
        workspace.active_tab,
        config,
        clamp_split,
    );
    // Bookmarks go through the same gate: reopened months later, they are more
    // likely to name a market that has left the config.
    for entry in &mut workspace.saved {
        entry.active_tab = filter_tabs(
            &mut entry.tabs,
            &mut entry.parked,
            entry.active_tab,
            config,
            clamp_split,
        );
    }
    // A bookmark waiting only on parked markets stays; one with nothing left at
    // all is dropped: every name in the menu opens something, now or later.
    workspace.saved.retain(|entry| {
        if entry.tabs.is_empty() && entry.parked.is_empty() {
            tracing::info!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "UI_STATE_NAMED_DROPPED",
                name = %entry.name,
                action = "forget_bookmark",
                "a named workspace has no tab left to open"
            );
            return false;
        }
        true
    });
    workspace
}

/// Whether one of `tabs` that can open is on the market of `parked`, which then
/// stays parked.
fn shows(tabs: &[SavedTab], parked: &SavedTab) -> bool {
    let rules = &quantick_engine::bar_registry::BUILTIN_BARS;
    let market = |tab: &&SavedTab| tab.feed == parked.feed && tab.symbol == parked.symbol;
    (tabs.iter().filter(market)).any(|tab| rules.parse(&tab.flow_bars).is_ok())
}

/// One line naming the tabs that wait for a market the configuration does not
/// offer, startup and bookmarks together, grouped by feed: `None` when none wait.
/// One parked behind an open tab on its market is not named.
#[must_use]
pub fn parked_notice(workspace: &Workspace) -> Option<String> {
    let mut by_feed = std::collections::BTreeMap::<&str, usize>::new();
    let bookmarks = workspace.saved.iter().map(|one| (&one.tabs, &one.parked));
    for (tabs, parked) in bookmarks.chain([(&workspace.tabs, &workspace.parked)]) {
        for tab in parked.iter().filter(|tab| !shows(tabs, tab)) {
            *by_feed.entry(tab.feed.as_str()).or_default() += 1;
        }
    }
    let parts: Vec<String> = by_feed
        .into_iter()
        .map(|(feed, count)| {
            let noun = if count == 1 { "tab" } else { "tabs" };
            format!("{count} {noun} waiting for {feed}")
        })
        .collect();
    (!parts.is_empty()).then(|| parts.join(", "))
}

/// The named arrangement called `name`, if the file has one.
///
/// The app searches its own in-memory copy of the list, so this exists for
/// the tests that assert what actually reached the disk — which is the one
/// question a unit test on a persistence layer should be asking.
#[cfg(test)]
fn named<'a>(workspace: &'a Workspace, name: &str) -> Option<&'a NamedArrangement> {
    workspace.saved.iter().find(|entry| entry.name == name)
}

/// The workspace file's format: v1 kept starred tools inside `[chrome]`.
pub const FORMAT: Format = Format {
    current: FORMAT_VERSION,
    oldest: 1,
    migrate,
};

fn migrate(from: u32, raw: &mut toml::Table) -> Result<(), StoreError> {
    match from {
        1 => {
            lift_starred_tools(raw);
            Ok(())
        }
        // v2 -> v3: a recipe reads either pane shape, so the text stays.
        2 => Ok(()),
        _ => versioned_store::no_step(from, raw),
    }
}

/// v1 → v2: starred tools move from the startup `[chrome]` to the top level.
///
/// Favorites were part of the arrangement once, so a bookmark saved before
/// the trader starred anything wiped the rail on open. They are a standing
/// choice: the startup chrome's list is lifted unless the file already has a
/// top-level one, which wins, and bookmarks' copies are dropped, not merged.
fn lift_starred_tools(raw: &mut toml::Table) {
    let take = |chrome: Option<&mut toml::Value>| {
        chrome
            .and_then(toml::Value::as_table_mut)
            .and_then(|chrome| chrome.remove("favorite_tools"))
    };
    let lifted = take(raw.get_mut("chrome"));
    if let Some(saved) = raw.get_mut("saved").and_then(toml::Value::as_array_mut) {
        for entry in saved {
            take(entry.get_mut("chrome"));
        }
    }
    let has_own = raw
        .get("favorite_tools")
        .and_then(toml::Value::as_array)
        .is_some_and(|tools| !tools.is_empty());
    let lifted =
        lifted.filter(|tools| !has_own && tools.as_array().is_none_or(|tools| !tools.is_empty()));
    let Some(lifted) = lifted else {
        return;
    };
    tracing::info!(
        target: "quantick::app",
        schema_version = 1_u8,
        event_code = "UI_STATE_FAVORITES_LIFTED",
        tools = lifted.as_array().map_or(0, Vec::len),
        action = "favorites_are_a_standing_choice",
        "starred tools moved out of the saved arrangement"
    );
    raw.insert("favorite_tools".to_owned(), lifted);
}

/// Park every tab `config` can no longer open and reopen every parked one it
/// offers again and no tab here shows, drop a tab whose bar rule no control could
/// produce, bring the survivors' values back inside their controls' domains, and
/// return the index of the tab that was active, or of the next one kept. Shared
/// by the startup and every named arrangement. Parked tabs are kept verbatim, so
/// a restore that changes nothing writes them back byte for byte.
pub fn filter_tabs(
    tabs: &mut Vec<SavedTab>,
    parked: &mut Vec<SavedTab>,
    active_tab: usize,
    config: &AppConfig,
    clamp_split: fn(f32) -> f32,
) -> usize {
    let offered = |tab: &SavedTab| {
        config
            .feed(&tab.feed)
            .is_some_and(|feed| feed.symbols.contains(&tab.symbol))
    };
    let (back, waiting): (Vec<_>, Vec<_>) =
        (std::mem::take(parked).into_iter()).partition(|tab| offered(tab) && !shows(tabs, tab));
    for tab in &back {
        tracing::info!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "UI_STATE_TAB_UNPARKED",
            feed = %tab.feed,
            symbol = %tab.symbol,
            action = "reopen_tab",
            "a parked tab's market is offered again"
        );
    }
    *parked = waiting;
    tabs.extend(back);
    let before = tabs.len();
    let mut kept = Vec::with_capacity(before);
    let mut active = active_tab;
    for (at, tab) in std::mem::take(tabs).into_iter().enumerate() {
        if at == active_tab {
            active = kept.len();
        }
        if !offered(&tab) {
            tracing::info!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "UI_STATE_TAB_PARKED",
                feed = %tab.feed,
                symbol = %tab.symbol,
                action = "park_tab",
                "saved workspace names a market the configuration does not offer"
            );
            parked.push(tab);
        } else if let Err(error) = quantick_engine::bar_registry::BUILTIN_BARS.parse(&tab.flow_bars)
        {
            tracing::info!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "UI_STATE_TAB_DROPPED",
                feed = %tab.feed,
                symbol = %tab.symbol,
                spec = %tab.flow_bars,
                %error,
                action = "skip_tab",
                "saved workspace names a bar spec no control could produce"
            );
        } else {
            kept.push(tab);
        }
    }
    *tabs = kept;
    if tabs.len() != before {
        tracing::info!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "UI_STATE_RESTORED_PARTIAL",
            saved = before,
            restored = tabs.len(),
            action = "open_surviving_tabs",
            "part of a saved arrangement could not be restored"
        );
    }
    for tab in tabs.iter_mut() {
        tab.split_fraction = tab.split_fraction.map(clamp_split);
        // A time interval that no longer parses costs the pane its interval, not the
        // tab its market.
        if let Some(spec) = &tab.time_bars
            && !quantick_engine::bar_registry::BUILTIN_BARS
                .parse(spec)
                .is_ok_and(|spec| spec.time_interval_ms().is_some())
        {
            tab.time_bars = None;
        }
    }
    active.min(tabs.len().saturating_sub(1))
}

/// Parse a workspace file, reporting why it is not one: the bundle import gate.
/// Stricter than [`load`], which opens on defaults; an import must say what was wrong.
pub fn validate(text: &str) -> Result<(), StoreError> {
    versioned_store::validate::<Workspace>(text, &FORMAT, "workspace")
}

/// The workspace in `text`, migrated to this build's version. [`load`] and
/// [`load_for_edit`] handle an unusable file oppositely; the parse is shared.
fn parse(text: &str) -> Result<Workspace, Unusable> {
    let mut workspace: Workspace = versioned_store::parse_versioned(text, &FORMAT)?;
    workspace.replace_unknown_bars();
    Ok(workspace)
}

/// Load the saved workspace, an older version migrated; the default (nothing
/// saved) when the file is missing, unreadable or from an unknown version:
/// reported, never half-read. An unusable file is first set aside, and a newer
/// one left in place (see [`crate::versioned_store`]), so no later save
/// overwrites it.
#[must_use]
pub fn load(path: &Path) -> Workspace {
    let mut workspace: Workspace = versioned_store::open(path, "Workspace", parse)
        .loaded()
        .unwrap_or_default();
    // As in the workspaces file, which a tab's held copies are compared with.
    workspace.rename_scripts(crate::script_library::twin_name);
    workspace
}

/// The file as it stands, for an edit that changes one field and writes the rest
/// back untouched. `None` means "do not write here".
///
/// Unlike [`load`], an unreadable or unknown-version file is `None`: swapping a
/// field into the default and saving would erase a workspace this build merely
/// failed to understand. A missing file is `Some(default)`.
#[must_use]
pub fn load_for_edit(path: &Path) -> Option<Workspace> {
    match versioned_store::read(path, parse) {
        Ok(workspace) => Some(workspace.unwrap_or_default()),
        Err(unusable) => {
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "UI_STATE_NOT_OURS_TO_EDIT",
                path = %path.display(),
                ?unusable,
                action = "leave_the_file_alone",
                "an unreadable or unknown-version workspace is not rewritten"
            );
            None
        }
    }
}

/// Write the workspace. The status line says "saved" only on `Ok`.
pub fn save(path: &Path, workspace: &Workspace) -> Result<(), StoreError> {
    let workspace = workspace.clone().into_current_format();
    let written = toml::to_string_pretty(&workspace)
        .map_err(StoreError::parse)
        .and_then(|text| crate::atomic_write::atomic_write(path, text).map_err(StoreError::Io));
    report_unsaved(
        written,
        path,
        "UI_STATE_WRITE_FAILED",
        "workspace_not_saved",
    )
}

/// Save a captured desk together with the layout catalogue it references.
/// Drawing writes retain their independent policy. If either configuration
/// document fails, report failure; a retry can safely write both again.
pub fn save_cockpit(
    path: &Path,
    document: &Workspace,
    layouts: &mut quantick_workspace::layout_store::LayoutStore,
    reason: &'static str,
) -> Result<(), StoreError> {
    let written = match crate::market_settings::commit_layouts(layouts) {
        Ok(_) => save(path, document),
        Err(error) => {
            tracing::warn!(
                target: "quantick::app", schema_version = 1_u8,
                event_code = "UI_STATE_LAYOUTS_WRITE_FAILED",
                path = %path.display(), layouts_path = %layouts.path().display(),
                %error, action = "workspace_not_saved",
                "could not save the workspace's layout catalogue"
            );
            Err(error)
        }
    };
    let saved = written.is_ok();
    tracing::info!(
        target: "quantick::app",
        schema_version = 1_u8,
        event_code = "UI_STATE_SAVED",
        path = %path.display(),
        tabs = document.tabs.len(),
        saved,
        reason,
        action = if saved { "workspace_written" } else { "workspace_not_written" },
        "workspace save"
    );
    written
}

/// Forget the saved workspace: the next launch opens on the configured defaults.
/// `true` when nothing is left on disk (a missing file is a success).
pub fn forget(path: &Path) -> bool {
    // Deleting the file is a store write too, so the write refusals apply.
    if versioned_store::guard(path).is_err() {
        return false;
    }
    match std::fs::remove_file(path) {
        Ok(()) => true,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => true,
        Err(error) => {
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "UI_STATE_FORGET_FAILED",
                path = %path.display(),
                %error,
                action = "workspace_kept",
                "could not delete the workspace file"
            );
            false
        }
    }
}

#[cfg(test)]
#[path = "ui_state_inline_tests.rs"]
mod ui_state_inline_tests;

#[cfg(test)]
#[path = "migration_tests.rs"]
mod migration_tests;

/// Every context chart's opening bar rule, top to bottom, from the rules a
/// workspace saved. A rule that does not parse takes the default interval for
/// its slot, logged, so the slots after it still line up with their charts. A
/// file written before the stack existed carries only `time_bars`, which is
/// the top chart's and an interval.
pub fn saved_context_bars(bars: &[String], time_bars: Option<&str>) -> Vec<BarConfiguration> {
    let rules = &quantick_engine::bar_registry::BUILTIN_BARS;
    if bars.is_empty() {
        let top = time_bars.and_then(|text| rules.parse(text).ok());
        return top
            .filter(|spec| spec.time_interval_ms().is_some())
            .into_iter()
            .collect();
    }
    let default = TIME.of(quantick_engine::DEFAULT_TIME_INTERVAL_MS);
    let opening = |(slot, text): (usize, &String)| {
        rules.parse(text).unwrap_or_else(|error| {
            // Empty is a slot nobody named a rule for.
            if !text.is_empty() {
                tracing::warn!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "UI_STATE_CONTEXT_BARS_UNREADABLE",
                    slot,
                    spec = %text,
                    %error,
                    action = "open_on_the_default_interval",
                    "a context chart's saved bar rule does not parse"
                );
            }
            default
        })
    };
    bars.iter().enumerate().map(opening).collect()
}

/// Update the popup position without committing the live workspace arrangement.
pub fn write_inspector_position(
    path: &Path,
    session: &quantick_workspace::workspace_commit::WorkspaceCommitSession,
    position: Option<[f32; 2]>,
) -> bool {
    let Some(file) = session.prepare_inspector(load(path), position) else {
        return false;
    };
    let saved = save(path, &file).is_ok();
    tracing::info!(
        target: "quantick::app", schema_version = 1_u8,
        event_code = "UI_STATE_POPUP_POSITION_SAVED", path = %path.display(),
        parked = position.is_some(), saved,
        action = if saved { "position_written" } else { "position_not_written" },
        "properties popup position"
    );
    saved
}

/// Apply a standing choice to the saved document, preserving its arrangement.
///
/// Returns `None` when the saved document could not be read safely.
pub fn edit_session_file(
    path: &Path,
    session: &quantick_workspace::workspace_commit::WorkspaceCommitSession,
    edit: quantick_workspace::workspace_commit::DocumentEdit,
    event_code: &'static str,
) -> Option<bool> {
    let file = session.prepare_edit(load_for_edit(path), edit)?;
    let written = save(path, &file).is_ok();
    tracing::info!(
        target: "quantick::app", schema_version = 1_u8,
        event_code, path = %path.display(), written,
        action = if written { "file_updated" } else { "file_not_written" },
        "a standing choice was written to the workspace file"
    );
    Some(written)
}
