//! Which markets of a venue's list answer one `list_symbols`.

use std::fmt::Display;

use quantick_plugin_protocol::{PluginSymbolInfoWire, PluginToHostMsg};

/// The most markets one answer carries: one past the 50 quantick lists, so it
/// can say there are more.
pub const MAX_ANSWERED: usize = 51;

/// The `symbols_list` for `request_id`: the markets of `list` whose symbol or
/// description holds `query`, the exact symbol first, then those it starts, the
/// list's own order within each. A list that could not be read says why.
#[must_use]
pub fn answer<E: Display>(
    request_id: u64,
    query: Option<&str>,
    list: Result<&Vec<PluginSymbolInfoWire>, E>,
) -> PluginToHostMsg {
    let (symbols, error) = match list {
        Ok(list) => (matching(list, query.unwrap_or_default()), None),
        Err(why) => (
            Vec::new(),
            Some(format!("could not read the exchange's list: {why}")),
        ),
    };
    PluginToHostMsg::SymbolsList {
        request_id,
        symbols,
        error,
    }
}

fn matching(list: &[PluginSymbolInfoWire], query: &str) -> Vec<PluginSymbolInfoWire> {
    let needle = query.trim().to_lowercase();
    let mut found: Vec<(u8, &PluginSymbolInfoWire)> = list
        .iter()
        .filter_map(|one| {
            let symbol = one.symbol.to_lowercase();
            let described = one.description.as_deref().unwrap_or_default();
            let rank = if symbol == needle {
                0
            } else if symbol.starts_with(&needle) {
                1
            } else if symbol.contains(&needle) || described.to_lowercase().contains(&needle) {
                2
            } else {
                return None;
            };
            Some((rank, one))
        })
        .collect();
    found.sort_by_key(|(rank, _)| *rank);
    let kept = found.into_iter().take(MAX_ANSWERED);
    kept.map(|(_, one)| one.clone()).collect()
}

#[cfg(test)]
#[path = "list_tests.rs"]
mod list_tests;
