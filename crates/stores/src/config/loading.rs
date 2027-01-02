//! Loading: config sources, load and startup-selection errors, and parsing with added symbols.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use super::{AppConfig, CONFIG_FILENAME, EMBEDDED_DEFAULT};
use crate::removed_looks::{RETIRED_LOOK, is_removed_look, venue_look};
use crate::symbols_file::AddedSymbols;

/// Where a loaded [`AppConfig`] came from, for logging.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigSource {
    /// An explicit path from the `QUANTICK_CONFIG` environment variable.
    EnvPath(PathBuf),
    /// The conventional [`CONFIG_FILENAME`] in the working directory.
    WorkingDir(PathBuf),
    Embedded,
}

impl std::fmt::Display for ConfigSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConfigSource::EnvPath(p) => write!(f, "{} (QUANTICK_CONFIG)", p.display()),
            ConfigSource::WorkingDir(p) => write!(f, "{}", p.display()),
            ConfigSource::Embedded => write!(f, "<built-in default>"),
        }
    }
}

#[derive(Debug)]
pub enum ConfigError {
    /// The file at the given path could not be read.
    Read { path: PathBuf, message: String },
    /// The TOML could not be parsed.
    Parse {
        source: ConfigSource,
        message: String,
    },
    /// The parsed config failed validation.
    Invalid {
        source: ConfigSource,
        message: String,
    },
}

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConfigError::Read { path, message } => {
                write!(f, "cannot read config '{}': {message}", path.display())
            }
            ConfigError::Parse { source, message } => {
                write!(f, "invalid TOML in config {source}: {message}")
            }
            ConfigError::Invalid { source, message } => {
                write!(f, "config {source} is inconsistent: {message}")
            }
        }
    }
}

impl std::error::Error for ConfigError {}

/// A startup-only feed/symbol override does not resolve against the loaded
/// catalog.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StartupSelectionError {
    /// An environment variable could not be represented as UTF-8.
    #[error("{variable} is not valid Unicode")]
    NonUnicode { variable: &'static str },
    /// The requested feed id is absent from the loaded catalog.
    #[error(
        "QUANTICK_DEFAULT_FEED='{feed}' is not a configured feed; available feeds: {}",
        .available.join(", ")
    )]
    FeedNotConfigured {
        feed: String,
        available: Vec<String>,
    },
    /// The requested symbol does not belong to the requested feed.
    #[error(
        "QUANTICK_DEFAULT_SYMBOL='{symbol}' is not offered by feed '{feed}'; available symbols: {}",
        .available.join(", ")
    )]
    SymbolNotOffered {
        feed: String,
        symbol: String,
        available: Vec<String>,
    },
}

/// Change only the startup feed/symbol selection. Atomic: neither default changes
/// unless the pair resolves; a feed override alone keeps the configured symbol.
///
/// # Errors
///
/// Returns [`StartupSelectionError`] when the feed is absent or the symbol is
/// not offered by that feed.
pub fn apply_startup_selection(
    config: &mut AppConfig,
    feed_override: Option<&str>,
    symbol_override: Option<&str>,
) -> Result<(), StartupSelectionError> {
    let feed = feed_override.map_or_else(|| config.default_feed.clone(), str::to_owned);
    let symbol = symbol_override.map_or_else(|| config.default_symbol.clone(), str::to_owned);

    let Some(feed_config) = config.feed(&feed) else {
        return Err(StartupSelectionError::FeedNotConfigured {
            feed,
            available: config.feeds.iter().map(|item| item.id.clone()).collect(),
        });
    };
    if !feed_config.symbols.contains(&symbol) {
        return Err(StartupSelectionError::SymbolNotOffered {
            feed,
            symbol,
            available: feed_config.symbols.clone(),
        });
    }

    config.open_on(feed, symbol);
    Ok(())
}

/// Parse `text`, fold in the user's added symbols, then validate (additions must
/// pass the same checks).
pub(super) fn parse(
    text: &str,
    source: ConfigSource,
    added: &AddedSymbols,
) -> Result<AppConfig, ConfigError> {
    let mut config: AppConfig = toml::from_str(text).map_err(|e| ConfigError::Parse {
        source: source.clone(),
        message: e.to_string(),
    })?;
    config.merge_added_symbols(added);
    replace_unknown_default_bars(&mut config);
    config.validate().map_err(|message| ConfigError::Invalid {
        source: source.clone(),
        message: message.to_string(),
    })?;
    warn_of_ignored_settings(&config);
    Ok(config)
}

/// A `default_bars` naming a bar kind this build does not have opens on the
/// default tick bar, so an older config still starts the app.
fn replace_unknown_default_bars(config: &mut AppConfig) {
    for feed in &mut config.feeds {
        let Some(bars) = &mut feed.default_bars else {
            continue;
        };
        if quantick_engine::bar_registry::BUILTIN_BARS.replace_unknown(bars) {
            tracing::warn!(target: "quantick::app", schema_version = 1_u8,
                event_code = "DEFAULT_BARS_REPLACED", feed = %feed.id,
                spec = %bars, action = "open_default_tick_bar",
                "default_bars names a bar kind that does not exist; opening on tick");
        }
    }
}

/// One warning for each feed that still sets a line nothing reads.
fn warn_of_ignored_settings(config: &AppConfig) {
    let set = config.feeds.iter();
    for feed in set.filter(|feed| feed.idle_timeout_secs.is_some()) {
        tracing::warn!(target: "quantick::app", schema_version = 1_u8,
            event_code = "FEED_SETTING_IGNORED", feed = %feed.id,
            setting = "idle_timeout_secs", action = "remove_the_line",
            "idle_timeout_secs is ignored: the plugin times its own streams, \
             so the line can be removed");
    }
}

/// Point every feed that declares a removed look at its venue's kept one, in
/// one line however many do. [`RETIRED_LOOK`] keeps reading as the active look.
/// Run once the plugins are registered: a venue's look is its plugin's fact.
pub(super) fn redirect_declared_looks(config: &mut AppConfig) {
    let mut moved = BTreeSet::new();
    for feed in &mut config.feeds {
        let kept = venue_look(Some(feed.manifest())).to_owned();
        let declared = feed.bubble_preset.iter_mut();
        for name in declared.chain(feed.symbol_bubble_presets.values_mut()) {
            if name == RETIRED_LOOK || !is_removed_look(name) {
                continue;
            }
            moved.insert(format!("{}: {name} -> {kept}", feed.id));
            name.clone_from(&kept);
        }
    }
    if !moved.is_empty() {
        let moved = moved.into_iter().collect::<Vec<_>>().join(", ");
        tracing::info!(target: "quantick::app", schema_version = 1_u8,
            event_code = "FEED_BUBBLE_PRESET_REPLACED", moved, action = "use_the_venue_look",
            "the feed config names bubble looks that were removed");
    }
}

/// Parse with the added symbols, falling back to the config alone (with a warning)
/// when the additions make it invalid: an app-written file must never stop the app
/// starting. A config invalid on its own is still a hard error.
pub(super) fn parse_with_additions(
    text: &str,
    source: ConfigSource,
    added: &AddedSymbols,
    added_path: &Path,
) -> Result<AppConfig, ConfigError> {
    let merged = match parse(text, source.clone(), added) {
        Ok(config) => return Ok(config),
        Err(error) => error,
    };
    let clean = parse(text, source, &AddedSymbols::default())?;
    tracing::warn!(
        target: "quantick::app",
        schema_version = 1_u8,
        event_code = "SYMBOL_CATALOG_REJECTED",
        path = %added_path.display(),
        entries = added.entries().map(|(_, symbols)| symbols.len()).sum::<usize>(),
        feeds = added.entries().count(),
        reason = %merged,
        action = "start_without_added_symbols",
        "the added-symbols file does not fit the current config; ignoring it"
    );
    Ok(clean)
}

pub fn parse_config_source(
    text: &str,
    source: &ConfigSource,
    added_path: &Path,
) -> Result<AppConfig, ConfigError> {
    let added = crate::symbols_file::load(added_path);
    parse_with_additions(text, source.clone(), &added, added_path)
}

/// Resolve the launch document once so app-private sections reach only their owner.
pub fn read_config_source(
    explicit: Option<PathBuf>,
) -> Result<(String, ConfigSource), ConfigError> {
    let source = if let Some(path) = explicit {
        ConfigSource::EnvPath(path)
    } else if Path::new(CONFIG_FILENAME).is_file() {
        ConfigSource::WorkingDir(CONFIG_FILENAME.into())
    } else {
        return Ok((EMBEDDED_DEFAULT.to_owned(), ConfigSource::Embedded));
    };
    let path = match &source {
        ConfigSource::EnvPath(path) | ConfigSource::WorkingDir(path) => path,
        ConfigSource::Embedded => return Ok((EMBEDDED_DEFAULT.to_owned(), source)),
    };
    let text = std::fs::read_to_string(path).map_err(|error| ConfigError::Read {
        path: path.clone(),
        message: error.to_string(),
    })?;
    Ok((text, source))
}
