//! The venue's public list of perpetuals, asked over its websocket, as
//! `list_symbols` answers it. No account and no key.

use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use quantick_plugin_protocol::PluginSymbolInfoWire;
use serde_json::Value;
use tokio_tungstenite::tungstenite::Message;

/// The longest the list is waited for, connecting included.
const LIST_TIMEOUT: Duration = Duration::from_secs(8);
const REQUEST_ID: u64 = 1;

/// The `meta` info request, as a websocket `post`.
fn request() -> String {
    serde_json::json!({
        "method": "post",
        "id": REQUEST_ID,
        "request": { "type": "info", "payload": { "type": "meta" } }
    })
    .to_string()
}

/// The markets of the reply to [`request`]; `None` for another frame. Delisted
/// coins are left out, and so is a name with a lower-case letter (`kPEPE`):
/// this plugin asks the venue in capitals and could not open it. The venue
/// states no fixed price step, so none is sent.
///
/// # Errors
/// The venue refused the request.
pub fn parse(text: &str) -> Option<Result<Vec<PluginSymbolInfoWire>, String>> {
    let frame: Value = serde_json::from_str(text).ok()?;
    let data = frame.get("data")?;
    if data.get("id").and_then(Value::as_u64) != Some(REQUEST_ID) {
        return None;
    }
    let universe = data.pointer("/response/payload/data/universe");
    let Some(universe) = universe.and_then(Value::as_array) else {
        return Some(Err("the venue refused the request".to_owned()));
    };
    let listed = universe
        .iter()
        .filter(|coin| coin.get("isDelisted").and_then(Value::as_bool) != Some(true))
        .filter_map(|coin| coin.get("name").and_then(Value::as_str))
        .filter(|name| *name == name.to_uppercase())
        .map(|name| PluginSymbolInfoWire {
            symbol: name.to_owned(),
            description: Some(format!("{name} perpetual")),
            exchange: None,
            tick_size: None,
        });
    Some(Ok(listed.collect()))
}

async fn ask(url: &str) -> Result<Vec<PluginSymbolInfoWire>, String> {
    let connected = crate::connect::connect(url).await;
    let mut socket = connected.map_err(|error| error.to_string())?;
    let sent = socket.send(Message::Text(request())).await;
    sent.map_err(|error| error.to_string())?;
    while let Some(frame) = socket.next().await {
        if let Message::Text(text) = frame.map_err(|error| error.to_string())?
            && let Some(listed) = parse(&text)
        {
            return listed;
        }
    }
    Err("the venue closed the connection".to_owned())
}

/// The venue's list.
///
/// # Errors
/// It could not be read within the time allowed.
pub async fn listing(url: &str) -> Result<Vec<PluginSymbolInfoWire>, String> {
    let answered = tokio::time::timeout(LIST_TIMEOUT, ask(url)).await;
    answered.unwrap_or_else(|_| Err("the venue did not answer".to_owned()))
}

#[cfg(test)]
#[path = "symbols_tests.rs"]
mod symbols_tests;
