use std::collections::BTreeSet;

use serde_json::{Value, json};

use super::*;
use crate::{HostToPluginMsg, PluginToHostMsg};

/// The JSON lines under "Execution extension" in the specification.
fn documented_examples() -> Vec<Value> {
    let doc = include_str!("../../../docs/plugins/EXECUTION.md");
    let (_, section) = doc
        .split_once("\n## Execution extension\n")
        .expect("the specification has the section");
    section
        .lines()
        .filter(|line| line.starts_with('{'))
        .map(|line| serde_json::from_str(line).expect("an example is one JSON object"))
        .collect()
}

fn kind_of(message: &Value) -> &str {
    message["type"].as_str().expect("a message has a type")
}

fn reencode(message: &Value) -> Value {
    if let Ok(typed) = HostToPluginMsg::deserialize(message) {
        return serde_json::to_value(typed).expect("a core message encodes");
    }
    let typed = PluginToHostMsg::deserialize(message)
        .unwrap_or_else(|error| panic!("{}: {error}", kind_of(message)));
    serde_json::to_value(typed).expect("a plugin message encodes")
}

fn account() -> AccountName {
    AccountName {
        login: 7,
        server: "S".to_string(),
        trade_mode: TradeMode::Demo,
    }
}

fn declared(stops: StopStyle, linked_exits: bool) -> PluginExecution {
    PluginExecution {
        version: PLUGIN_EXECUTION_VERSION_V1,
        venue: "Example Broker".to_string(),
        stops,
        linked_exits,
        flatten_cancels: FlattenCancels::Own,
    }
}

#[test]
fn every_execution_message_round_trips_its_documented_example() {
    let examples = documented_examples();
    for example in &examples {
        let encoded = reencode(example);
        // The two older messages also encode the optional fields the example omits.
        if matches!(kind_of(example), "hello" | "quote_reference") {
            for (field, value) in example.as_object().expect("an object") {
                assert_eq!(&encoded[field], value, "{} {field}", kind_of(example));
            }
        } else {
            assert_eq!(&encoded, example);
        }
    }
    let documented: BTreeSet<&str> = examples.iter().map(kind_of).collect();
    let expected = BTreeSet::from([
        "hello",
        "quote_reference",
        "shutdown",
        "exec_watch",
        "order_place",
        "protect_place",
        "order_amend",
        "order_cancel",
        "flatten",
        "exec_snapshot_request",
        "exec_account",
        "exec_link",
        "exec_status",
        "order_report",
        "position_report",
        "request_result",
        "flatten_result",
        "exec_snapshot",
    ]);
    assert_eq!(documented, expected);
}

#[test]
fn documented_orders_pass_validation() {
    let execution = declared(StopStyle::Limit, true);
    for example in documented_examples() {
        match HostToPluginMsg::deserialize(&example) {
            Ok(HostToPluginMsg::OrderPlace(order)) => {
                assert_eq!(order.validate(&execution), Ok(()))
            }
            Ok(HostToPluginMsg::ProtectPlace(set)) => assert_eq!(set.validate(&execution), Ok(())),
            _ => {}
        }
    }
}

#[test]
fn execution_decimals_are_exact_strings() {
    let place = |quantity: Value, price: Value| {
        HostToPluginMsg::deserialize(json!({
            "type": "order_place", "account": account(), "id": "a", "symbol": "X", "side": "buy", "kind": "limit",
            "role": "entry", "quantity": quantity, "price": price,
        }))
    };
    let exact = "0.1234567890123456789012345678";
    let Ok(HostToPluginMsg::OrderPlace(order)) = place(json!("2"), json!(exact)) else {
        panic!("28 decimal places are held exactly");
    };
    assert_eq!(order.price.expect("a price").to_string(), exact);
    for text in [
        "0",
        "0.5",
        "10",
        "1.50",
        "-7.25",
        "168050.3333333333333333333333",
    ] {
        let Ok(HostToPluginMsg::OrderPlace(order)) = place(json!("2"), json!(text)) else {
            panic!("{text} is a plain decimal");
        };
        assert_eq!(order.price.expect("a price").to_string(), text);
    }

    for (case, quantity, price) in [
        ("integer quantity", json!(2), json!("1")),
        ("float quantity", json!(0.1), json!("1")),
        ("float price", json!("2"), json!(168000.5)),
        ("too many digits", json!("2"), json!(format!("{exact}9"))),
        ("empty text", json!("2"), json!("")),
        ("scientific notation", json!("2"), json!("1e3")),
        ("digit separator", json!("1_000"), json!("1")),
        (
            "28 places after six digits",
            json!("2"),
            json!("168050.3333333333333333333333333333"),
        ),
        ("plus sign", json!("+5"), json!("1")),
        ("no digit before the point", json!("2"), json!(".5")),
        ("no digit after the point", json!("2"), json!("5.")),
        ("leading zeros", json!("005"), json!("1")),
        ("negative with a leading zero", json!("2"), json!("-05")),
        ("sign alone", json!("2"), json!("-")),
        ("two points", json!("2"), json!("1.2.3")),
    ] {
        assert!(place(quantity, price).is_err(), "{case}");
    }
}

/// One, if the row names `field`.
fn given(row: &str, field: &str) -> Option<Decimal> {
    row.split(' ')
        .any(|name| name == field)
        .then_some(Decimal::ONE)
}

#[test]
fn order_place_carries_exactly_the_prices_of_its_kind() {
    use OrderKind::{Limit, Market, Stop};
    use OrderRole::{Close, Entry, Target};
    let (market, limit) = (StopStyle::Market, StopStyle::Limit);
    for (stops, kind, role, quantity, prices, accepted) in [
        (limit, Market, Entry, 1, "", true),
        (limit, Market, Entry, 1, "price", false),
        (limit, Limit, Close, 1, "price", true),
        (limit, Limit, Entry, 1, "", false),
        (market, Stop, Entry, 1, "stop", true),
        (market, Stop, Entry, 1, "stop stop_limit", false),
        (limit, Stop, Entry, 1, "stop stop_limit", true),
        (limit, Stop, Entry, 1, "stop", false),
        (limit, Stop, Entry, 1, "price", false),
        (limit, Limit, Target, 1, "price", false),
        (limit, Limit, OrderRole::Stop, 1, "price", false),
        (limit, Market, Entry, 0, "", false),
        (limit, Market, Entry, -1, "", false),
    ] {
        let order = OrderPlace {
            account: account(),
            id: "a".to_string(),
            symbol: "X".to_string(),
            side: OrderSide::Buy,
            kind,
            role,
            quantity: Decimal::from(quantity),
            price: given(prices, "price"),
            stop_price: given(prices, "stop"),
            stop_limit: given(prices, "stop_limit"),
        };
        let verdict = order.validate(&declared(stops, true));
        assert_eq!(
            verdict.is_ok(),
            accepted,
            "{stops:?} {order:?}: {verdict:?}"
        );
    }
}

#[test]
fn protect_place_pairs_each_id_with_its_prices() {
    let (market, limit) = (StopStyle::Market, StopStyle::Limit);
    let (s, t) = (Some("s"), Some("t"));
    for (stops, linked, stop_id, target_id, prices, accepted) in [
        (market, true, Some("flatten-1"), None, "stop", false),
        (limit, true, s, t, "stop stop_limit target", true),
        (limit, false, s, t, "stop stop_limit target", false),
        (limit, true, s, s, "stop stop_limit target", false),
        (market, false, s, None, "stop", true),
        (market, true, s, None, "", false),
        (limit, true, s, None, "stop", false),
        (limit, true, Some(" "), None, "stop stop_limit", false),
        (limit, false, None, t, "target", true),
        (limit, true, None, t, "stop stop_limit target", false),
        (limit, true, None, t, "", false),
        (limit, true, None, None, "", false),
    ] {
        let set = ProtectPlace {
            account: account(),
            stop_id: stop_id.map(str::to_string),
            target_id: target_id.map(str::to_string),
            symbol: "X".to_string(),
            side: OrderSide::Sell,
            quantity: Decimal::ONE,
            stop_price: given(prices, "stop"),
            stop_limit: given(prices, "stop_limit"),
            target_price: given(prices, "target"),
        };
        let verdict = set.validate(&declared(stops, linked));
        assert_eq!(verdict.is_ok(), accepted, "{stops:?} {set:?}: {verdict:?}");
    }
}

#[test]
fn the_smaller_rules_are_checked_by_type() {
    let core = |message: Value| {
        HostToPluginMsg::deserialize(message)
            .expect("a core message")
            .validate(&declared(StopStyle::Limit, true))
            .is_ok()
    };
    let amend = json!({"type": "order_amend", "account": account(), "request": 1, "id": "a"});
    assert!(!core(amend.clone()), "an amend without a price");
    for field in ["price", "stop_price", "stop_limit"] {
        let mut one = amend.clone();
        one[field] = json!("1");
        assert!(core(one.clone()), "an amend of {field} alone");
        let at_market = HostToPluginMsg::deserialize(one)
            .expect("an amend")
            .validate(&declared(StopStyle::Market, true));
        assert_eq!(at_market.is_ok(), field != "stop_limit", "{field}");
    }

    for (own, role, id, symbol, accepted) in [
        (true, None, Some("a"), "X", true),
        (true, None, None, "X", false),
        (true, None, Some(" "), "X", false),
        (true, None, Some("a "), "X", false),
        (false, None, None, "X", true),
        (false, None, Some(""), "X", false),
        (false, Some("close"), None, "X", false),
        (false, Some("close"), Some("flatten-4"), "X", true),
        (false, Some("entry"), None, "X", true),
        (false, None, None, " X", false),
        (false, None, None, "", false),
    ] {
        let report = OrderReport::deserialize(json!({
            "id": id, "own": own, "role": role, "symbol": symbol, "side": "buy",
            "kind": "market", "status": "filled", "quantity": "1", "filled": "1",
        }))
        .expect("a report");
        assert_eq!(report.validate().is_ok(), accepted, "{report:?}");
    }

    for (version, accepted) in [(0, false), (PLUGIN_EXECUTION_VERSION_V1, true), (2, false)] {
        let mut execution = declared(StopStyle::Limit, true);
        execution.version = version;
        assert_eq!(execution.validate().is_ok(), accepted, "version {version}");
    }

    use OrderStatus::{
        Cancelled, Expired, Filled, PartiallyFilled, Queued, Rejected, Unknown, Working,
    };
    for (statuses, last) in [
        ([Filled, Cancelled, Rejected, Expired], true),
        ([Queued, Working, PartiallyFilled, Unknown], false),
    ] {
        for status in statuses {
            assert_eq!(status.is_final(), last, "{status:?}");
        }
    }
}

#[test]
fn an_execution_the_core_cannot_read_refuses_the_whole_hello() {
    let hello = |stops: &str| {
        PluginToHostMsg::deserialize(json!({
            "type": "hello", "protocol": 1, "plugin_id": "a", "version": "1", "secret": "s",
            "execution": {"version": 1, "venue": "V", "stops": stops, "linked_exits": true,
                "flatten_cancels": "own"},
        }))
    };
    assert!(hello("limit").is_ok());
    assert!(hello("trailing").is_err());

    let null = PluginToHostMsg::deserialize(json!({
        "type": "hello", "protocol": 1, "plugin_id": "a", "version": "1", "secret": "s",
        "execution": null,
    }));
    assert!(
        matches!(
            null,
            Ok(PluginToHostMsg::Hello {
                execution: None,
                ..
            })
        ),
        "null declares no execution: {null:?}"
    );
}

/// Each row changes one field of a message that passes.
#[test]
fn a_price_that_is_not_above_zero_and_a_blank_symbol_or_id_are_refused() {
    let stop = json!({"type": "order_place", "account": account(), "id": "a", "symbol": "X", "side": "buy",
        "kind": "stop", "role": "entry", "quantity": "1", "stop_price": "2", "stop_limit": "3"});
    let limit = json!({"type": "order_place", "account": account(), "id": "a", "symbol": "X", "side": "buy",
        "kind": "limit", "role": "entry", "quantity": "1", "price": "2"});
    let set = json!({"type": "protect_place", "account": account(), "stop_id": "s", "target_id": "t", "symbol": "X",
        "side": "sell", "quantity": "1", "stop_price": "2", "stop_limit": "1",
        "target_price": "3"});
    let amend = json!({"type": "order_amend", "account": account(), "request": 1, "id": "a", "price": "1",
        "stop_price": "2", "stop_limit": "3"});
    let cancel = json!({"type": "order_cancel", "account": account(), "request": 1, "id": "a"});
    let watch = json!({"type": "exec_watch", "symbol": "X"});
    let flatten = json!({"type": "flatten", "account": account(), "request": 1, "symbol": "X"});
    let snapshot = json!({"type": "exec_snapshot_request", "request": 1, "symbol": "X"});

    let verdict = |message: &Value| {
        HostToPluginMsg::deserialize(message)
            .expect("a core message")
            .validate(&declared(StopStyle::Limit, true))
    };
    let (symbol, id): (&[&str], &[&str]) = (&["symbol"], &["id"]);
    let place: &[&str] = &["symbol", "id"];
    let (no_prices, all): (&[&str], &[&str]) = (&[], &["price", "stop_price", "stop_limit"]);
    let set_prices: &[&str] = &["stop_price", "stop_limit", "target_price"];
    for (message, prices, names) in [
        (stop, &all[1..], place),
        (limit, &all[..1], place),
        (set, set_prices, &["symbol", "stop_id", "target_id"]),
        (amend, all, id),
        (cancel, no_prices, id),
        (watch, no_prices, symbol),
        (flatten, no_prices, symbol),
        (snapshot, no_prices, symbol),
    ] {
        assert_eq!(verdict(&message), Ok(()), "{message}");
        let prices = prices.iter().map(|field| (field, ["0", "0.00", "-1"]));
        let blank = names.iter().map(|field| (field, ["", " ", "\t"]));
        let padded = names.iter().map(|field| (field, [" X", "X ", "X\n"]));
        for (field, values) in prices.chain(blank).chain(padded) {
            for value in values {
                let mut broken = message.clone();
                broken[*field] = json!(value);
                let error = verdict(&broken).expect_err(field).to_string();
                let reason = match (*field, value.trim().is_empty()) {
                    ("symbol", true) => "symbol must not be empty",
                    ("symbol", false) => "a symbol has white space around it",
                    ("id" | "stop_id" | "target_id", true) => "id must not be empty",
                    ("id" | "stop_id" | "target_id", false) => "id has white space around it",
                    _ => "price that is not above zero",
                };
                assert!(
                    error.contains(reason),
                    "{field} '{value}' in {message}: {error}"
                );
            }
        }
    }
}

#[test]
fn a_bad_price_in_a_set_is_reported_under_its_own_id() {
    for (field, id) in [
        ("stop_price", "s"),
        ("stop_limit", "s"),
        ("target_price", "t"),
    ] {
        let mut set = json!({"account": account(), "stop_id": "s", "target_id": "t", "symbol": "X", "side": "sell",
            "quantity": "1", "stop_price": "2", "stop_limit": "1", "target_price": "3"});
        set[field] = json!("0");
        let error = ProtectPlace::deserialize(set)
            .expect("a set")
            .validate(&declared(StopStyle::Limit, true))
            .expect_err(field);
        assert!(
            error.to_string().contains(&format!("'{id}'")),
            "{field}: {error}"
        );
    }
}

/// The same line, read for market data and read to trade by.
#[test]
fn an_execution_session_never_rounds_the_last_price() {
    let exact = "0.1234567890123456789012345678";
    for (last, market_data, execution) in [
        (json!(exact), true, true),
        (json!(format!("{exact}9")), true, false),
        (json!(168_050), true, false),
        (json!("1_000"), true, false),
        (Value::Null, true, true),
        (json!("abc"), false, false),
    ] {
        let line = json!({"type": "quote_reference", "symbol": "X", "last": last});
        let read = PluginToHostMsg::deserialize(&line);
        assert_eq!(read.is_ok(), market_data, "market data {last}: {read:?}");
        let read = ExecutionQuote::deserialize(&line);
        assert_eq!(read.is_ok(), execution, "execution {last}: {read:?}");
        if let (Ok(quote), Some(text)) = (read, last.as_str()) {
            assert_eq!(
                quote.last.map(|last| last.to_string()).as_deref(),
                Some(text)
            );
        }
    }
}

#[test]
fn a_new_order_never_takes_the_id_of_a_flatten() {
    for (id, accepted) in [
        ("flatten-4", false),
        ("flatten-", false),
        ("flatten", true),
        ("k-flatten-4", true),
    ] {
        let order = HostToPluginMsg::deserialize(json!({
            "type": "order_place", "account": account(), "id": id, "symbol": "X", "side": "buy", "kind": "market",
            "role": "entry", "quantity": "1",
        }))
        .expect("an order");
        let verdict = order.validate(&declared(StopStyle::Limit, true));
        assert_eq!(verdict.is_ok(), accepted, "{id}: {verdict:?}");
    }
}

#[test]
fn an_execution_quote_needs_a_name_and_a_price_above_zero() {
    for (symbol, last, accepted) in [
        ("X", json!("1"), true),
        ("X", Value::Null, true),
        ("X", json!("0"), false),
        ("X", json!("-1"), false),
        (" ", json!("1"), false),
        ("X ", json!("1"), false),
    ] {
        let quote =
            ExecutionQuote::deserialize(json!({"symbol": symbol, "last": last})).expect("a quote");
        assert_eq!(quote.validate().is_ok(), accepted, "{quote:?}");
    }
}

#[test]
fn a_flatten_result_always_says_what_was_sent_and_what_is_left() {
    let answer = json!({"type": "flatten_result", "request": 4, "sent": false, "orders": []});
    let read = PluginToHostMsg::deserialize(&answer).expect("an answer");
    assert_eq!(serde_json::to_value(read).expect("encodes"), answer);
    for field in ["request", "sent", "orders"] {
        let mut broken = answer.clone();
        broken.as_object_mut().expect("an object").remove(field);
        assert!(
            PluginToHostMsg::deserialize(broken).is_err(),
            "without {field}"
        );
    }
}

/// Each form alone and nested in a snapshot, which must judge it alike.
#[test]
fn a_position_without_net_is_unknown_and_only_when_inferred() {
    let known = Some(Decimal::from(-2));
    for (fields, expected) in [
        (
            json!({"net": "-2", "avg_price": "5", "inferred": false}),
            Some(known),
        ),
        (json!({"net": "-2", "inferred": true}), Some(known)),
        (
            json!({"net": "0", "inferred": true}),
            Some(Some(Decimal::ZERO)),
        ),
        (json!({"inferred": true}), Some(None)),
        (
            json!({"net": null, "avg_price": null, "inferred": true}),
            Some(None),
        ),
        (json!({"inferred": false}), None),
        (json!({"net": null, "inferred": false}), None),
        (json!({"avg_price": "5", "inferred": true}), None),
        (
            json!({"net": null, "avg_price": "5", "inferred": true}),
            None,
        ),
        (json!({"net": -2, "inferred": false}), None),
        (json!({"net": "", "inferred": true}), None),
        (json!({"net": "-2"}), None),
        (json!({"net": "-2", "inferred": null}), None),
        (json!({"net": "-2", "inferred": "true"}), None),
        (json!({"net": true, "inferred": true}), None),
        (json!({"net": ["-2"], "inferred": true}), None),
        // A misspelt key is not read, so the position is unknown and never zero.
        (json!({"Net": "-2", "inferred": true}), Some(None)),
        (json!({"Net": "-2", "inferred": false}), None),
    ] {
        let mut alone = fields.clone();
        alone["symbol"] = json!("X");
        let nested = json!({"type": "exec_snapshot", "request": 1, "symbol": "X", "orders": [],
            "position": alone, "complete": true});
        alone["type"] = json!("position_report");
        let read = |line: &Value| serde_json::from_str::<PluginToHostMsg>(&line.to_string());
        let position = match read(&alone) {
            Ok(PluginToHostMsg::PositionReport(position)) => Some(position),
            _ => None,
        };
        let in_snapshot = match read(&nested) {
            Ok(PluginToHostMsg::ExecSnapshot { position, .. }) => Some(position),
            _ => None,
        };
        assert_eq!(position, in_snapshot, "{fields}");
        assert_eq!(
            position.as_ref().map(|position| position.net),
            expected,
            "{fields}"
        );
        if let Some(position) = position {
            let written = serde_json::to_value(&position).expect("a position encodes");
            assert_eq!(
                written.get("net").is_some(),
                position.net.is_some(),
                "{written}"
            );
            let again = PositionReport::deserialize(written).expect("what is written is read");
            assert_eq!(again, position, "{fields}");
        }
    }
}

/// Every message that can send something says for which account.
#[test]
fn a_message_that_sends_is_not_read_without_its_account() {
    let mut sending = BTreeSet::new();
    for example in documented_examples() {
        let Ok(message) = HostToPluginMsg::deserialize(&example) else {
            continue;
        };
        let named = message.account().map(|account| json!(account));
        assert_eq!(named.as_ref(), example.get("account"), "{example}");
        if named.is_none() {
            continue;
        }
        sending.insert(kind_of(&example).to_string());
        for account in [
            Value::Null,
            json!(7),
            json!({"login": 7, "server": "S"}),
            json!({"login": 7, "trade_mode": "demo"}),
            json!({"server": "S", "trade_mode": "demo"}),
            json!({"login": 7, "server": null, "trade_mode": "demo"}),
            json!({"login": 7, "server": "S", "trade_mode": "live"}),
            json!({"login": "7", "server": "S", "trade_mode": "demo"}),
            json!({"login": -7, "server": "S", "trade_mode": "demo"}),
        ] {
            let mut broken = example.clone();
            broken["account"] = account;
            assert!(HostToPluginMsg::deserialize(&broken).is_err(), "{broken}");
        }
        let mut without = example.clone();
        without
            .as_object_mut()
            .expect("an object")
            .remove("account");
        assert!(HostToPluginMsg::deserialize(&without).is_err(), "{without}");
        for server in ["", " ", "S "] {
            let mut blank = example.clone();
            blank["account"]["server"] = json!(server);
            let error = HostToPluginMsg::deserialize(&blank)
                .expect("a core message")
                .validate(&declared(StopStyle::Limit, true))
                .expect_err("a server without a name");
            assert!(error.to_string().contains("a server"), "{blank}: {error}");
        }
    }
    let expected = [
        "flatten",
        "order_amend",
        "order_cancel",
        "order_place",
        "protect_place",
    ];
    assert!(sending.iter().eq(expected), "{sending:?}");
}

#[test]
fn a_refusal_with_a_reason_from_later_is_still_read() {
    let order = json!({"type": "order_report", "id": "a", "own": true, "symbol": "X",
        "side": "buy", "kind": "market", "status": "rejected", "quantity": "1", "filled": "0"});
    let request = json!({"type": "request_result", "request": 1, "ok": false});
    let flatten = json!({"type": "flatten_result", "request": 1, "sent": false, "orders": []});
    for answer in [order, request, flatten] {
        for (reason, expected) in [
            (None, None),
            (
                Some("account_mismatch"),
                Some(RefusalReason::AccountMismatch),
            ),
            (Some("not_known_yet"), Some(RefusalReason::Other)),
        ] {
            let mut line = answer.clone();
            if let Some(reason) = reason {
                line["reason"] = json!(reason);
            }
            let answer: PluginToHostMsg =
                serde_json::from_str(&line.to_string()).expect("an answer");
            if expected != Some(RefusalReason::Other) {
                assert_eq!(serde_json::to_value(&answer).expect("encodes"), line);
            }
            let read = match answer {
                PluginToHostMsg::OrderReport(order) => order.reason,
                PluginToHostMsg::RequestResult { reason, .. }
                | PluginToHostMsg::FlattenResult { reason, .. } => reason,
                other => panic!("{other:?}"),
            };
            assert_eq!(read, expected, "{line}");
        }
    }
}
