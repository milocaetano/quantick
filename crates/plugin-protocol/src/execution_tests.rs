use std::collections::BTreeSet;

use serde_json::{Value, json};

use super::*;
use crate::{HostToPluginMsg, PluginToHostMsg};

/// The JSON lines under "Execution extension" in the specification.
fn documented_examples() -> Vec<Value> {
    let doc = include_str!("../../../docs/plugins/PROTOCOL.md");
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
            "type": "order_place", "id": "a", "symbol": "X", "side": "buy", "kind": "limit",
            "role": "entry", "quantity": quantity, "price": price,
        }))
    };
    let exact = "0.1234567890123456789012345678";
    let Ok(HostToPluginMsg::OrderPlace(order)) = place(json!("2"), json!(exact)) else {
        panic!("28 decimal places are held exactly");
    };
    assert_eq!(order.price.expect("a price").to_string(), exact);

    for (case, quantity, price) in [
        ("integer quantity", json!(2), json!("1")),
        ("float quantity", json!(0.1), json!("1")),
        ("float price", json!("2"), json!(168000.5)),
        ("too many digits", json!("2"), json!(format!("{exact}9"))),
        ("empty text", json!("2"), json!("")),
        ("scientific notation", json!("2"), json!("1e3")),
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
    let amend = json!({"type": "order_amend", "request": 1, "id": "a"});
    assert!(!core(amend.clone()), "an amend without a price");
    for field in ["price", "stop_price", "stop_limit"] {
        let mut one = amend.clone();
        one[field] = json!("1");
        assert!(core(one), "an amend of {field} alone");
    }

    for (own, id, accepted) in [
        (true, Some("a"), true),
        (true, None, false),
        (false, None, true),
    ] {
        let report = OrderReport::deserialize(json!({
            "id": id, "own": own, "symbol": "X", "side": "buy", "kind": "market",
            "status": "filled", "quantity": "1", "filled": "1",
        }))
        .expect("a report");
        assert_eq!(report.validate().is_ok(), accepted, "own {own}, id {id:?}");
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
}
