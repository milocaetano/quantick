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

#[test]
fn order_place_carries_exactly_the_prices_of_its_kind() {
    use OrderKind::{Limit, Market, Stop};
    use OrderRole::{Close, Entry, Target};
    let one = Some(Decimal::ONE);
    let (market, limit) = (StopStyle::Market, StopStyle::Limit);
    for (case, stops, kind, role, quantity, [price, stop_price, stop_limit], accepted) in [
        ("market", limit, Market, Entry, 1, [None, None, None], true),
        (
            "market with a price",
            limit,
            Market,
            Entry,
            1,
            [one, None, None],
            false,
        ),
        ("limit", limit, Limit, Close, 1, [one, None, None], true),
        (
            "limit without a price",
            limit,
            Limit,
            Entry,
            1,
            [None, None, None],
            false,
        ),
        (
            "stop-market",
            market,
            Stop,
            Entry,
            1,
            [None, one, None],
            true,
        ),
        (
            "stop-market with a limit",
            market,
            Stop,
            Entry,
            1,
            [None, one, one],
            false,
        ),
        ("stop-limit", limit, Stop, Entry, 1, [None, one, one], true),
        (
            "stop-limit without its limit",
            limit,
            Stop,
            Entry,
            1,
            [None, one, None],
            false,
        ),
        (
            "stop priced as a limit",
            limit,
            Stop,
            Entry,
            1,
            [one, None, None],
            false,
        ),
        (
            "protective role",
            limit,
            Limit,
            Target,
            1,
            [one, None, None],
            false,
        ),
        (
            "stop role",
            limit,
            Limit,
            OrderRole::Stop,
            1,
            [one, None, None],
            false,
        ),
        (
            "zero quantity",
            limit,
            Market,
            Entry,
            0,
            [None, None, None],
            false,
        ),
        (
            "negative quantity",
            limit,
            Market,
            Entry,
            -1,
            [None, None, None],
            false,
        ),
    ] {
        let order = OrderPlace {
            id: "a".to_string(),
            symbol: "X".to_string(),
            side: OrderSide::Buy,
            kind,
            role,
            quantity: Decimal::from(quantity),
            price,
            stop_price,
            stop_limit,
        };
        let verdict = order.validate(&declared(stops, true));
        assert_eq!(verdict.is_ok(), accepted, "{case}: {verdict:?}");
    }
}

#[test]
fn protect_place_pairs_each_id_with_its_prices() {
    let one = Some(Decimal::ONE);
    let (market, limit) = (StopStyle::Market, StopStyle::Limit);
    let (s, t) = (Some("s"), Some("t"));
    for (
        case,
        stops,
        linked,
        [stop_id, target_id],
        [stop_price, stop_limit, target_price],
        accepted,
    ) in [
        ("linked pair", limit, true, [s, t], [one, one, one], true),
        (
            "pair at an unlinked plugin",
            limit,
            false,
            [s, t],
            [one, one, one],
            false,
        ),
        (
            "stop alone",
            market,
            false,
            [s, None],
            [one, None, None],
            true,
        ),
        (
            "target alone",
            limit,
            false,
            [None, t],
            [None, None, one],
            true,
        ),
        (
            "no id",
            limit,
            true,
            [None, None],
            [None, None, None],
            false,
        ),
        (
            "blank id",
            limit,
            true,
            [Some(" "), None],
            [one, one, None],
            false,
        ),
        ("one id twice", limit, true, [s, s], [one, one, one], false),
        (
            "stop without a price",
            market,
            true,
            [s, None],
            [None, None, None],
            false,
        ),
        (
            "stop-limit without its limit",
            limit,
            true,
            [s, None],
            [one, None, None],
            false,
        ),
        (
            "target with stop prices",
            limit,
            true,
            [None, t],
            [one, one, one],
            false,
        ),
        (
            "target without a price",
            limit,
            true,
            [None, t],
            [None, None, None],
            false,
        ),
    ] {
        let set = ProtectPlace {
            stop_id: stop_id.map(str::to_string),
            target_id: target_id.map(str::to_string),
            symbol: "X".to_string(),
            side: OrderSide::Sell,
            quantity: Decimal::ONE,
            stop_price,
            stop_limit,
            target_price,
        };
        let verdict = set.validate(&declared(stops, linked));
        assert_eq!(verdict.is_ok(), accepted, "{case}: {verdict:?}");
    }
}
