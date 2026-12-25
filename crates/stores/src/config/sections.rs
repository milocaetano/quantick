//! A launch document can carry a section only its owner reads (a provider
//! key, say). It is lifted out before the shared document is parsed, so it
//! never reaches [`AppConfig`], which is `Debug` and `Clone`.
use super::{AppConfig, ConfigError, ConfigSource, parse_config_source, read_config_source};
use serde::de::DeserializeOwned;
use std::path::Path;

/// Parse `text` without `section`, handing that section (or its default when
/// absent) to `admit` first, so its refusal wins over the shared document's.
///
/// # Errors
///
/// [`ConfigError::Parse`] for invalid TOML; [`ConfigError::Invalid`] for a
/// section that does not deserialize, one `admit` refuses, or a shared
/// document that fails validation.
pub fn parse_with_private_section<T: DeserializeOwned + Default, U>(
    text: &str,
    source: &ConfigSource,
    added_path: &Path,
    section: &str,
    admit: impl FnOnce(T) -> Result<U, &'static str>,
) -> Result<(AppConfig, U), ConfigError> {
    let mut table: toml::Table = toml::from_str(text).map_err(|error| ConfigError::Parse {
        source: source.clone(),
        message: format!(
            "invalid TOML at byte {:?}",
            error.span().map(|span| span.start)
        ),
    })?;
    let invalid = |message: String| ConfigError::Invalid {
        source: source.clone(),
        message,
    };
    let private = table
        .remove(section)
        .map(toml::Value::try_into::<T>)
        .transpose()
        .map_err(|_| invalid(format!("invalid {section} settings")))?
        .unwrap_or_default();
    let admitted = admit(private).map_err(|message| invalid(message.into()))?;
    let shared = toml::to_string(&table).map_err(|_| invalid("invalid chart settings".into()))?;
    let config = parse_config_source(&shared, source, added_path)?;
    Ok((config, admitted))
}

/// Load the launch config the way [`read_config_source`] resolves it — the
/// explicit path, then the working directory's file, then the embedded
/// default — handing `section` to `admit` as [`parse_with_private_section`]
/// does. The caller supplies the explicit path; nothing here reads the
/// environment.
///
/// # Errors
///
/// [`ConfigError`] when a present external file cannot be read, parsed or
/// validated, or `admit` refuses the section.
pub fn load_with_private_section<T: DeserializeOwned + Default, U>(
    explicit: Option<&Path>,
    added_path: &Path,
    section: &str,
    admit: impl FnOnce(T) -> Result<U, &'static str>,
) -> Result<(AppConfig, ConfigSource, U), ConfigError> {
    let (text, source) = read_config_source(explicit.map(Path::to_path_buf))?;
    let (config, admitted) =
        parse_with_private_section(&text, &source, added_path, section, admit)?;
    Ok((config, source, admitted))
}

#[cfg(test)]
#[path = "sections_tests.rs"]
mod tests;
