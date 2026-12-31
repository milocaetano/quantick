//! The silence a Binance REST host asks for. Its request weight is counted per
//! address, so one refusal quiets every client of that host in the process:
//! trades, candles and book alike.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::time::Instant;

/// A request the host refused, or one held back while it asked for silence.
pub(crate) struct Refused {
    /// The wait the host named, or what is left of it.
    pub(crate) retry_after: Option<Duration>,
}

/// Fallback wait when a rate-limit response carries no `Retry-After`.
pub(crate) const DEFAULT_RETRY_WAIT: Duration = Duration::from_secs(1);

/// HTTP statuses Binance uses to say "stop": 429 asks, 418 has stopped asking.
const STOP_STATUSES: [u16; 2] = [429, 418];

/// Until when each host asked for no request.
static QUIET_UNTIL: Mutex<BTreeMap<String, Instant>> = Mutex::new(BTreeMap::new());

fn quiet_until() -> MutexGuard<'static, BTreeMap<String, Instant>> {
    QUIET_UNTIL.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Refuses while `host` asked for silence; ask before every request to it.
pub(crate) fn may_ask(host: &str) -> Result<(), Refused> {
    let until = quiet_until().get(host).copied();
    match until.map(|until| until.saturating_duration_since(Instant::now())) {
        Some(left) if !left.is_zero() => Err(Refused {
            retry_after: Some(left),
        }),
        _ => Ok(()),
    }
}

/// The refusal in `response`, if it is one, with the wait it names. `host` is
/// quiet until then; a shorter wait never cuts a longer one.
pub(crate) fn heed(host: &str, response: &reqwest::Response) -> Result<(), Refused> {
    if !STOP_STATUSES.contains(&response.status().as_u16()) {
        return Ok(());
    }
    let named = response.headers().get(reqwest::header::RETRY_AFTER);
    let retry_after = named
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<u64>().ok())
        .map(Duration::from_secs);
    let now = Instant::now();
    let until = now
        .checked_add(retry_after.unwrap_or(DEFAULT_RETRY_WAIT))
        .unwrap_or(now);
    let mut hosts = quiet_until();
    let held = hosts.entry(host.to_owned()).or_insert(until);
    *held = until.max(*held);
    Err(Refused { retry_after })
}
