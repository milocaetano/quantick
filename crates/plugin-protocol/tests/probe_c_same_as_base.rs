//! Black-box probe: the same lines through this crate and through a copy of the
//! types as they were at the merge base, compared by what each one answers.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[allow(dead_code, unused_imports, clippy::all)]
mod base_copy;

use quantick_plugin_protocol::{HostToPluginMsg, PluginExecution, PluginToHostMsg};
use serde::{Serialize, de::DeserializeOwned};
use std::fmt::Debug;

/// Each spelling is a raw JSON token.
const DECIMALS: &[&str] = &[
    r#""5""#,
    r#""-5""#,
    r#""0""#,
    r#""-0""#,
    r#""1_000""#,
    r#""+5""#,
    r#""1e3""#,
    r#"".5""#,
    r#""5.""#,
    r#"" 5""#,
    r#""5 ""#,
    r#""""#,
    r#""abc""#,
    r#""1.23456789012345678901234567890123""#,
    r#""168050.00000000000000000000000000001""#,
    r#""79228162514264337593543950335""#,
    r#""79228162514264337593543950336""#,
    "5",
    "-5",
    "5.25",
    "0.1",
    "1e3",
    "1.23456789012345678901234567890123",
    "18446744073709551616",
    "null",
    "true",
    "[]",
];

const NAMES: &[&str] = &[
    r#""BTCUSDT""#,
    r#""""#,
    r#"" ""#,
    r#"" PAD ""#,
    r#""\u00e7""#,
    "null",
    "5",
];

/// `@` is replaced by each decimal and `~` by each name.
const MARKET_TO_CORE: &[&str] = &[
    r#"{"type":"hello","protocol":1,"plugin_id":~,"version":"1","secret":"s"}"#,
    r#"{"type":"hello","protocol":1,"plugin_id":"p","version":"1","secret":"s","data_mode":"realtime","capabilities":{"book_capture":true,"order_routing":true}}"#,
    r#"{"type":"pong","seq":1}"#,
    r#"{"type":"notice","level":"working","symbol":~}"#,
    r#"{"type":"symbol_capabilities","symbol":~,"capabilities":{}}"#,
    r#"{"type":"tape_backfill","symbol":~,"trades":[{"timestamp_ms":1,"price":@,"quantity":@}],"complete":true}"#,
    r#"{"type":"tape_gap","symbol":~,"from_ms":1,"to_ms":2}"#,
    r#"{"type":"trade","symbol":~,"trade":{"timestamp_ms":1,"price":@,"quantity":"1","side":"buy","trade_id":"t","deal_count":2}}"#,
    r#"{"type":"trade","symbol":"S","trade":{"timestamp_ms":1,"price":"1","quantity":@}}"#,
    r#"{"type":"trades_batch","symbol":~,"trades":[{"timestamp_ms":1,"price":@,"quantity":"1"}]}"#,
    r#"{"type":"book_snapshot","symbol":~,"timestamp_ms":1,"bids":[{"price":@,"quantity":"1"}],"asks":[]}"#,
    r#"{"type":"book_delta","symbol":~,"timestamp_ms":1,"sequence":3,"bids":[],"asks":[{"price":"1","quantity":@}]}"#,
    r#"{"type":"ohlcv_history","request_id":1,"symbol":~,"interval_ms":1,"candles":[{"open_time_ms":1,"close_time_ms":2,"open":@,"high":@,"low":@,"close":@,"volume":@,"buy_volume":@}]}"#,
    r#"{"type":"history_prepended","request_id":1,"symbol":~,"trades":[{"timestamp_ms":1,"price":@,"quantity":"1"}]}"#,
    r#"{"type":"quote_reference","symbol":~,"last":@}"#,
    r#"{"type":"quote_reference","symbol":"S","timestamp_ms":1,"prev_close":@,"open":"1","tick_size":"1"}"#,
    r#"{"type":"quote_reference","symbol":"S","open":@,"high":"1"}"#,
    r#"{"type":"quote_reference","symbol":"S","high":@}"#,
    r#"{"type":"quote_reference","symbol":"S","low":@}"#,
    r#"{"type":"quote_reference","symbol":"S","tick_size":@,"data_mode":"delay"}"#,
    r#"{"type":"deal_counter","symbol":~,"timestamp_ms":1,"deals":2}"#,
    r#"{"type":"symbols_list","request_id":1,"symbols":[{"symbol":~,"tick_size":@}]}"#,
];

const MARKET_TO_PLUGIN: &[&str] = &[
    r#"{"type":"ping","seq":1}"#,
    r#"{"type":"subscribe_tape","symbol":~,"backfill_count":5}"#,
    r#"{"type":"unsubscribe_tape","symbol":~}"#,
    r#"{"type":"subscribe_book","symbol":~,"depth":5}"#,
    r#"{"type":"unsubscribe_book","symbol":~}"#,
    r#"{"type":"fetch_ohlcv","request_id":1,"symbol":~,"interval_ms":1,"span_ms":1}"#,
    r#"{"type":"load_older","request_id":1,"symbol":~,"before_ms":1,"count":1}"#,
    r#"{"type":"list_symbols","request_id":1,"query":~}"#,
    r#"{"type":"shutdown"}"#,
    r#"{"type":"not_a_message"}"#,
];

const EXECUTION_TO_PLUGIN: &[&str] = &[
    r#"{"type":"exec_watch","symbol":~}"#,
    r#"{"type":"order_place","id":~,"symbol":"S","side":"buy","kind":"limit","role":"entry","quantity":@,"price":"5"}"#,
    r#"{"type":"order_place","id":"k","symbol":~,"side":"buy","kind":"stop","role":"close","quantity":"1","stop_price":@,"stop_limit":@}"#,
    r#"{"type":"protect_place","stop_id":~,"symbol":"S","side":"sell","quantity":"1","stop_price":@,"stop_limit":@}"#,
    r#"{"type":"protect_place","target_id":~,"symbol":"S","side":"sell","quantity":"1","target_price":@}"#,
    r#"{"type":"order_amend","request":1,"id":~,"price":@}"#,
    r#"{"type":"order_cancel","request":1,"id":~}"#,
    r#"{"type":"flatten","request":1,"symbol":~}"#,
    r#"{"type":"exec_snapshot_request","request":1,"symbol":~}"#,
];

const EXECUTION_TO_CORE: &[&str] = &[
    r#"{"type":"exec_account","login":1,"server":"s","company":"c","trade_mode":"real","margin_mode":"hedging","balance":@,"currency":"BRL"}"#,
    r#"{"type":"order_report","id":~,"own":true,"symbol":"S","side":"buy","kind":"limit","status":"unknown","quantity":@,"filled":@}"#,
    r#"{"type":"position_report","symbol":~,"net":@,"inferred":true}"#,
    r#"{"type":"exec_snapshot","request":1,"symbol":"S","orders":[],"position":{"symbol":"S","net":@,"inferred":false},"complete":false}"#,
];

fn lines(templates: &[&str]) -> Vec<String> {
    let mut lines = Vec::new();
    for template in templates {
        for decimal in DECIMALS {
            lines.push(template.replace('@', decimal).replace('~', r#""S""#));
        }
        for name in NAMES {
            lines.push(template.replace('~', name).replace('@', r#""5""#));
        }
    }
    lines
}

/// The parsed message and the line it is written back as, or the refusal.
type Answer = Result<(String, String), String>;

fn answer<T: DeserializeOwned + Serialize + Debug>(line: &str) -> Answer {
    serde_json::from_str::<T>(line)
        .map(|msg| (format!("{msg:?}"), serde_json::to_string(&msg).unwrap()))
        .map_err(|error| error.to_string())
}

#[test]
fn probe_market_data_lines_are_answered_as_at_the_merge_base() {
    let mut accepted = 0;
    let mut refused = 0;
    for line in lines(MARKET_TO_CORE) {
        let now = answer::<PluginToHostMsg>(&line);
        assert_eq!(now, answer::<base_copy::PluginToHostMsg>(&line), "{line}");
        if now.is_ok() {
            accepted += 1;
        } else {
            refused += 1;
        }
    }
    for line in lines(MARKET_TO_PLUGIN) {
        let now = answer::<HostToPluginMsg>(&line);
        assert_eq!(now, answer::<base_copy::HostToPluginMsg>(&line), "{line}");
    }
    assert!(accepted > 100 && refused > 50, "{accepted} {refused}");
}

#[test]
fn probe_validate_passes_every_market_data_message() {
    let execution: PluginExecution = serde_json::from_str(
        r#"{"version":1,"venue":"V","stops":"market","linked_exits":false,"flatten_cancels":"all"}"#,
    )
    .unwrap();
    let mut checked = 0;
    for line in lines(MARKET_TO_PLUGIN) {
        if let Ok(msg) = serde_json::from_str::<HostToPluginMsg>(&line) {
            assert_eq!(msg.validate(&execution), Ok(()), "{line}");
            checked += 1;
        }
    }
    assert!(checked > 100, "{checked}");
}

#[test]
fn probe_the_wire_of_execution_differs_only_by_the_separator() {
    let mut separators = 0;
    let mut check = |line: &str, now: Answer, before: Answer| {
        if line.contains("1_000") {
            assert!(now.is_err() && before.is_ok(), "{line}");
            separators += 1;
        } else {
            assert_eq!(now, before, "{line}");
        }
    };
    for line in lines(EXECUTION_TO_PLUGIN) {
        check(
            &line,
            answer::<HostToPluginMsg>(&line),
            answer::<base_copy::HostToPluginMsg>(&line),
        );
    }
    for line in lines(EXECUTION_TO_CORE) {
        check(
            &line,
            answer::<PluginToHostMsg>(&line),
            answer::<base_copy::PluginToHostMsg>(&line),
        );
    }
    assert!(separators >= 8, "{separators}");
}
