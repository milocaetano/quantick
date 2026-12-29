//! The `[strategy_describe]` config section and the decision whether it
//! configures a provider. The key resolved here is handed only to a
//! [`Credential`]; the HTTP client that sends it stays in `shell-runtime`.
use super::credential::Credential;
use serde::Deserialize;
use std::sync::Arc;

/// Used when the section names no endpoint.
pub const DEFAULT_ENDPOINT: &str = "https://api.openai.com/v1/chat/completions";

/// The operator's section, read once at launch. Deliberately neither `Debug`
/// nor `Clone`: it may carry the key, so it never joins `AppConfig`.
#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    enabled: bool,
    provider: String,
    model: String,
    endpoint: Option<String>,
    key: Option<String>,
    key_env: Option<String>,
}

/// A provider the section configures, checked before any client exists.
pub struct ProviderPlan {
    pub model: String,
    /// Passed the string checks below; `app` still parses it as a URL.
    pub endpoint: String,
    pub credential: Arc<Credential>,
}

/// `Ok(None)` is "off": disabled, or the key is absent or blank.
///
/// # Errors
///
/// The refusal a misconfigured section reads as.
pub fn plan(
    settings: Settings,
    lookup: impl FnOnce(&str) -> Option<String>,
) -> Result<Option<ProviderPlan>, &'static str> {
    if !settings.enabled {
        return Ok(None);
    }
    if settings.provider != "openai-compatible" || settings.model.trim().is_empty() {
        return Err("Select openai-compatible and specify a model in strategy_describe");
    }
    let key = match (settings.key, settings.key_env) {
        (Some(_), Some(_)) => {
            return Err("Configure only one of key and key_env in strategy_describe");
        }
        (None, Some(name)) => lookup(&name),
        (key, None) => key,
    };
    let Some(key) = key.filter(|key| !key.trim().is_empty()) else {
        return Ok(None);
    };
    let endpoint = settings
        .endpoint
        .unwrap_or_else(|| DEFAULT_ENDPOINT.to_owned());
    if !endpoint_is_plain_http(&endpoint) {
        return Err("Use an HTTP(S) endpoint without embedded credentials or a fragment");
    }
    if is_plain_http_off_this_computer(&endpoint) {
        return Err(
            "Use HTTPS for the strategy_describe endpoint; plain HTTP is only for localhost, 127.0.0.1 or [::1]",
        );
    }
    let credential = Arc::new(Credential::new(key.trim()));
    credential.validate(&settings.model)?;
    Ok(Some(ProviderPlan {
        model: settings.model,
        endpoint,
        credential,
    }))
}

/// Stricter than a URL parser on purpose: a scheme prefix with no leading
/// space, no `#` anywhere, and no `@` before the query, so no spelling a
/// parser normalises (extra slashes, backslashes) can smuggle in userinfo.
fn endpoint_is_plain_http(endpoint: &str) -> bool {
    let has_prefix = |prefix: &str| {
        endpoint
            .get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
    };
    let before_query = endpoint.split('?').next().unwrap_or_default();
    (has_prefix("http://") || has_prefix("https://"))
        && !endpoint.contains('#')
        && !before_query.contains('@')
}

/// Plain HTTP sends the key unencrypted, so it may only stay on this computer.
/// The host is compared as written: a spelling a URL parser would normalise
/// matches no loopback name and is refused.
fn is_plain_http_off_this_computer(endpoint: &str) -> bool {
    let Some((scheme, rest)) = endpoint.split_once("://") else {
        return false;
    };
    if !scheme.eq_ignore_ascii_case("http") {
        return false;
    }
    let authority = rest.split(['/', '\\', '?']).next().unwrap_or_default();
    let host = match authority.rsplit_once(':') {
        Some((host, port)) if port.bytes().all(|byte| byte.is_ascii_digit()) => host,
        _ => authority,
    };
    !["localhost", "127.0.0.1", "[::1]"]
        .iter()
        .any(|loopback| host.eq_ignore_ascii_case(loopback))
}

#[cfg(test)]
#[path = "settings_tests.rs"]
mod tests;
