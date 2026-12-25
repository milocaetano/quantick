//! The launch environment as a document: every `QUANTICK_*` operator input a
//! default build reads, captured once through a lookup the composition root
//! hands in.
//!
//! Contract: [`LaunchEnv::capture`] reads only through its `lookup` and only
//! the names in the app's launch hook registration (`crates/ui-egui/src/launch.rs`
//! declares them; its test checks every read is declared). Nothing here reads
//! the process environment. A value that is not Unicode is ignored, except
//! the opening market, which [`LaunchEnv::selection`] refuses by variable
//! name. The window restore policy ([`restore_size`]) lives beside it because
//! it is the other half of what a launch decides before a window exists.

use std::ffi::OsString;
use std::path::PathBuf;

use crate::config::{AppConfig, StartupSelectionError, apply_startup_selection};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum LogFormat {
    #[default]
    Text,
    Json,
}

/// Folders the operator can point a store at for one run. Resolved by the
/// stores themselves, which ask the app's installed copy instead of the
/// environment.
#[derive(Debug, Default, Clone)]
pub struct OperatorPaths {
    /// `QUANTICK_DATA_DIR`: the folder that stands in for `Documents/Quantick`,
    /// so a test instance reads and writes nothing of the trader's.
    pub data_dir: Option<OsString>,
    /// `QUANTICK_REPLAY_DIR`: the folder the replay browser opens on.
    pub replay_dir: Option<String>,
    /// `QUANTICK_DEALS_DIR`: where deal recordings are written.
    pub deals_dir: Option<String>,
    /// `QUANTICK_INDICATORS_DIR`: the indicator script library.
    pub indicators_dir: Option<String>,
    /// `QUANTICK_STRATEGIES_DIR`: the strategy script library.
    pub strategies_dir: Option<String>,
    /// `QUANTICK_TRADES_DIR`: the paper-trading journal folder.
    pub trades_dir: Option<OsString>,
    /// `QUANTICK_BUBBLES`: an explicit bubble presets file.
    pub bubbles: Option<OsString>,
    /// `QUANTICK_THEME`: the appearance configuration file for this run.
    pub theme: Option<OsString>,
    /// The sync client's own root, when it states one. The system's variable,
    /// not a quantick input, so the composition root fills it itself.
    pub synced_root: Option<OsString>,
}

/// `QUANTICK_CONTROL_ACCESS`: whether local agent access opens with the
/// window, and with which grant. Exact values only; anything else is off.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum ControlAccessLaunch {
    #[default]
    Off,
    /// `1`: the observer, as the access panel's own button opens it.
    Observer,
    /// `screenshot`: the observer with evidence and screenshot ticked.
    Screenshot,
}

/// Everything the executable reads before it builds anything.
#[derive(Debug, Default, Clone)]
pub struct LaunchEnv {
    pub log_format: LogFormat,
    /// `QUANTICK_CONFIG`: an explicit feeds file.
    pub config_path: Option<PathBuf>,
    /// `QUANTICK_DEFAULT_FEED` and `QUANTICK_DEFAULT_SYMBOL`, raw.
    feed: Option<OsString>,
    symbol: Option<OsString>,
    /// `QUANTICK_BOOK_DEPTH`, raw; the feed crate parses and clamps it.
    pub book_depth: Option<String>,
    pub control_access: ControlAccessLaunch,
    pub paths: OperatorPaths,
}

impl LaunchEnv {
    /// Read every configuration input, once, through `lookup`.
    pub fn capture(mut lookup: impl FnMut(&str) -> Option<OsString>) -> Self {
        let mut text = |name: &str| lookup(name).and_then(|value| value.into_string().ok());
        let log_format = if text("QUANTICK_LOG_FORMAT")
            .is_some_and(|value| value.eq_ignore_ascii_case("json"))
        {
            LogFormat::Json
        } else {
            LogFormat::Text
        };
        let book_depth = text("QUANTICK_BOOK_DEPTH");
        let control_access = match text("QUANTICK_CONTROL_ACCESS").as_deref() {
            Some("1") => ControlAccessLaunch::Observer,
            Some("screenshot") => ControlAccessLaunch::Screenshot,
            _ => ControlAccessLaunch::Off,
        };
        let replay_dir = text("QUANTICK_REPLAY_DIR");
        let deals_dir = text("QUANTICK_DEALS_DIR");
        let indicators_dir = text("QUANTICK_INDICATORS_DIR");
        let strategies_dir = text("QUANTICK_STRATEGIES_DIR");
        Self {
            log_format,
            config_path: lookup("QUANTICK_CONFIG").map(PathBuf::from),
            feed: lookup("QUANTICK_DEFAULT_FEED"),
            symbol: lookup("QUANTICK_DEFAULT_SYMBOL"),
            book_depth,
            control_access,
            paths: OperatorPaths {
                data_dir: lookup("QUANTICK_DATA_DIR"),
                replay_dir,
                deals_dir,
                indicators_dir,
                strategies_dir,
                trades_dir: lookup("QUANTICK_TRADES_DIR"),
                bubbles: lookup("QUANTICK_BUBBLES"),
                theme: lookup("QUANTICK_THEME"),
                synced_root: None,
            },
        }
    }

    /// Whether this run named its opening market. An explicit request for one
    /// run wins over the market the saved workspace was last on.
    pub fn names_market(&self) -> bool {
        self.feed.is_some() || self.symbol.is_some()
    }

    /// The requested opening feed and symbol, as text.
    ///
    /// # Errors
    ///
    /// A value that is not Unicode names its variable.
    pub fn selection(&self) -> Result<(Option<String>, Option<String>), StartupSelectionError> {
        let unicode = |value: &Option<OsString>, variable: &'static str| match value {
            None => Ok(None),
            Some(raw) => raw
                .to_str()
                .map(|text| Some(text.to_owned()))
                .ok_or(StartupSelectionError::NonUnicode { variable }),
        };
        Ok((
            unicode(&self.feed, "QUANTICK_DEFAULT_FEED")?,
            unicode(&self.symbol, "QUANTICK_DEFAULT_SYMBOL")?,
        ))
    }

    /// Apply the requested opening market to a loaded config; see
    /// [`apply_startup_selection`].
    ///
    /// # Errors
    ///
    /// A value that is not Unicode, or a pair the catalog does not offer.
    pub fn apply_selection(&self, config: &mut AppConfig) -> Result<(), StartupSelectionError> {
        let (feed, symbol) = self.selection()?;
        apply_startup_selection(config, feed.as_deref(), symbol.as_deref())
    }
}

/// Size the window opens at when nothing asks for another.
pub const DEFAULT_WINDOW_PX: [f32; 2] = [1100.0, 650.0];
/// Smallest window the app will *reopen* at, whatever the last session left
/// behind.
///
/// The window itself has no minimum — it drags down to nothing, which is the
/// point. But a size is remembered across launches, and a chart squeezed to a
/// sliver and then closed would come back as a sliver: a window with no title
/// bar to grab and no edge to find. That is a trap the trader cannot get out
/// of from inside the app, so the *restore* path floors what it reads.
///
/// Small enough to be a deliberately tiny window, large enough to have an edge
/// and a title bar to drag. It is a recovery floor, not a layout one: nothing
/// about the chrome is promised at this size.
pub const REOPEN_FLOOR_PX: [f32; 2] = [320.0, 240.0];

/// The size a saved workspace reopens at, floored at [`REOPEN_FLOOR_PX`].
///
/// Not to protect the layout, which is free to be cramped, but so a session
/// closed on a sliver of a window reopens on something the trader can grab.
/// It is the whole of the restore policy and reads no environment.
pub fn restore_size(saved: Option<[f32; 2]>) -> [f32; 2] {
    saved.map_or(DEFAULT_WINDOW_PX, |[width, height]| {
        [
            width.max(REOPEN_FLOOR_PX[0]),
            height.max(REOPEN_FLOOR_PX[1]),
        ]
    })
}

#[cfg(test)]
#[path = "launch_env_tests.rs"]
mod tests;
