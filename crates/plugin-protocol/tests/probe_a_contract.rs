//! Black-box probe of the execution validators, through the public API only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use quantick_plugin_protocol::{
    Decimal, ExecutionQuote, HostToPluginMsg, OrderReport, OrderStatus, PluginExecution,
    PluginToHostMsg,
};
use serde_json::{Value, json};

fn plugin(stops: &str, linked: bool) -> PluginExecution {
    serde_json::from_value(json!({"version": 1, "venue": "V", "stops": stops,
        "linked_exits": linked, "flatten_cancels": "own"}))
    .unwrap()
}

/// `Ok` when the line parses and validates, else which step refused it and why.
fn send(line: &Value, execution: &PluginExecution) -> Result<(), String> {
    let msg: HostToPluginMsg =
        serde_json::from_str(&line.to_string()).map_err(|error| format!("parse: {error}"))?;
    msg.validate(execution)
        .map_err(|error| format!("validate: {error}"))
}

fn with(mut line: Value, field: &str, value: Value) -> Value {
    line[field] = value;
    line
}

fn market() -> Value {
    json!({"type": "order_place", "id": "k-1", "symbol": "WINZ26", "side": "buy",
        "kind": "market", "role": "entry", "quantity": "1"})
}

fn limit() -> Value {
    with(with(market(), "kind", json!("limit")), "price", json!("5"))
}

fn stop_with_limit() -> Value {
    with(
        with(
            with(market(), "kind", json!("stop")),
            "stop_price",
            json!("5"),
        ),
        "stop_limit",
        json!("4"),
    )
}

fn pair() -> Value {
    json!({"type": "protect_place", "stop_id": "the-stop", "target_id": "the-target",
        "symbol": "WINZ26", "side": "sell", "quantity": "1", "stop_price": "4",
        "stop_limit": "3", "target_price": "9"})
}

fn amend() -> Value {
    json!({"type": "order_amend", "request": 1, "id": "k-1", "price": "5",
        "stop_price": "6", "stop_limit": "7"})
}

/// Every message of the core, with each name it carries.
fn named_messages() -> Vec<(Value, Vec<&'static str>)> {
    vec![
        (
            json!({"type": "exec_watch", "symbol": "WINZ26"}),
            vec!["symbol"],
        ),
        (market(), vec!["id", "symbol"]),
        (limit(), vec!["id", "symbol"]),
        (stop_with_limit(), vec!["id", "symbol"]),
        (pair(), vec!["stop_id", "target_id", "symbol"]),
        (amend(), vec!["id"]),
        (
            json!({"type": "order_cancel", "request": 1, "id": "k-1"}),
            vec!["id"],
        ),
        (
            json!({"type": "flatten", "request": 1, "symbol": "WINZ26"}),
            vec!["symbol"],
        ),
        (
            json!({"type": "exec_snapshot_request", "request": 1, "symbol": "WINZ26"}),
            vec!["symbol"],
        ),
    ]
}

/// Every message of the core that has a price, with each price it carries.
fn priced_messages() -> Vec<(Value, Vec<&'static str>)> {
    vec![
        (limit(), vec!["price"]),
        (stop_with_limit(), vec!["stop_price", "stop_limit"]),
        (pair(), vec!["stop_price", "stop_limit", "target_price"]),
        (amend(), vec!["price", "stop_price", "stop_limit"]),
    ]
}

fn assert_all(failures: Vec<String>) {
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn probe_blank_names_are_refused_in_every_message_that_has_one() {
    let execution = plugin("limit", true);
    let mut failures = Vec::new();
    for (line, names) in named_messages() {
        assert_eq!(send(&line, &execution), Ok(()), "base message {line}");
        for name in names {
            // Space, tab and newline, no-break, ideographic, line separator, next line.
            for blank in [
                "", " ", "\t\r\n", "\u{a0}", "\u{3000}", "\u{2028}", "\u{85}",
            ] {
                let bad = with(line.clone(), name, json!(blank));
                match send(&bad, &execution) {
                    Err(why) if why.starts_with("validate:") => {}
                    other => failures.push(format!("{name}={blank:?} in {bad}: {other:?}")),
                }
            }
        }
    }
    assert_all(failures);
}

#[test]
fn probe_missing_null_and_non_string_names_never_validate() {
    let execution = plugin("limit", true);
    let mut failures = Vec::new();
    for (line, names) in named_messages() {
        for name in names {
            for value in [json!(null), json!(7), json!(["k"]), json!(true)] {
                let bad = with(line.clone(), name, value);
                if send(&bad, &execution).is_ok() {
                    failures.push(format!("accepted {bad}"));
                }
            }
            let mut absent = line.clone();
            absent.as_object_mut().unwrap().remove(name);
            if send(&absent, &execution).is_ok() {
                failures.push(format!("accepted without {name}: {absent}"));
            }
        }
    }
    assert_all(failures);
}

#[test]
fn probe_non_ascii_names_pass_and_keep_their_exact_text() {
    let execution = plugin("limit", true);
    for (line, names) in named_messages() {
        for name in names {
            for text in ["\u{e7}\u{e3}o-1", "\u{5e74}", "\u{1f600}", "e\u{301}"] {
                let good = with(line.clone(), name, json!(text));
                assert_eq!(send(&good, &execution), Ok(()), "{good}");
                let msg: HostToPluginMsg = serde_json::from_value(good).unwrap();
                assert_eq!(serde_json::to_value(&msg).unwrap()[name], json!(text));
            }
        }
    }
}

/// Observation, not a rule: padding and invisible characters pass everywhere.
#[test]
fn observed_padded_and_invisible_names_pass_untrimmed() {
    let execution = plugin("limit", true);
    for (line, names) in named_messages() {
        for name in names {
            for text in [" WINZ26", "WINZ26 ", "k-1\n", "\u{200b}", "\0"] {
                let odd = with(line.clone(), name, json!(text));
                assert_eq!(send(&odd, &execution), Ok(()), "{odd}");
                let msg: HostToPluginMsg = serde_json::from_value(odd).unwrap();
                assert_eq!(serde_json::to_value(&msg).unwrap()[name], json!(text));
            }
        }
    }
}

#[test]
fn probe_prices_at_or_below_zero_are_refused_by_validate() {
    let execution = plugin("limit", true);
    let mut failures = Vec::new();
    for (line, prices) in priced_messages() {
        for price in prices {
            for text in [
                "0",
                "-0",
                "0.0000000000000000000000000000",
                "-1",
                "-0.0000000000000000000000000001",
                "-79228162514264337593543950335",
            ] {
                let bad = with(line.clone(), price, json!(text));
                match send(&bad, &execution) {
                    Err(why) if why.contains("above zero") => {}
                    other => failures.push(format!("{price}={text} in {bad}: {other:?}")),
                }
            }
        }
    }
    assert_all(failures);
}

#[test]
fn probe_longest_exact_prices_pass_and_longer_ones_are_refused() {
    let execution = plugin("limit", true);
    let mut failures = Vec::new();
    let thousand = "9".repeat(1_000);
    let long_fraction = format!("1.{}", "3".repeat(1_000));
    for (line, prices) in priced_messages() {
        for price in prices {
            for text in [
                "79228162514264337593543950335",
                "0.0000000000000000000000000001",
                "7.9228162514264337593543950335",
            ] {
                let good = with(line.clone(), price, json!(text));
                if send(&good, &execution).is_err() {
                    failures.push(format!("refused {good}"));
                }
                let msg: HostToPluginMsg = serde_json::from_value(good).unwrap();
                let back = serde_json::to_value(&msg).unwrap();
                if back[price] != json!(text) {
                    failures.push(format!("{price} {text} went out as {}", back[price]));
                }
            }
            for text in [
                "79228162514264337593543950336",
                "0.00000000000000000000000000001",
                "7.92281625142643375935439503351",
                "168050.00000000000000000000000000001",
                thousand.as_str(),
                long_fraction.as_str(),
            ] {
                let bad = with(line.clone(), price, json!(text));
                match send(&bad, &execution) {
                    Err(why) if why.starts_with("parse:") => {}
                    other => failures.push(format!("{price}={text}: {other:?}")),
                }
            }
        }
    }
    assert_all(failures);
}

#[test]
fn probe_quantity_at_or_below_zero_or_too_long_is_refused() {
    let execution = plugin("limit", true);
    for line in [market(), limit(), stop_with_limit(), pair()] {
        for text in ["0", "-0", "-1", "0.00000000000000000000000000001", "1_0"] {
            let bad = with(line.clone(), "quantity", json!(text));
            assert!(send(&bad, &execution).is_err(), "{bad}");
        }
    }
}

#[test]
fn probe_a_bad_price_in_a_protective_set_names_the_order_it_belongs_to() {
    let execution = plugin("limit", true);
    for (price, own, other) in [
        ("stop_price", "the-stop", "the-target"),
        ("stop_limit", "the-stop", "the-target"),
        ("target_price", "the-target", "the-stop"),
    ] {
        for text in ["0", "-1"] {
            let why = send(&with(pair(), price, json!(text)), &execution).unwrap_err();
            assert!(why.contains(own) && !why.contains(other), "{price}: {why}");
        }
    }
    // One-order sets.
    let mut stop_only = pair();
    let fields = stop_only.as_object_mut().unwrap();
    fields.remove("target_id");
    fields.remove("target_price");
    let mut target_only = pair();
    let fields = target_only.as_object_mut().unwrap();
    for field in ["stop_id", "stop_price", "stop_limit"] {
        fields.remove(field);
    }
    for (line, price, own) in [
        (&stop_only, "stop_price", "the-stop"),
        (&stop_only, "stop_limit", "the-stop"),
        (&target_only, "target_price", "the-target"),
    ] {
        assert_eq!(send(line, &execution), Ok(()));
        let why = send(&with(line.clone(), price, json!("0")), &execution).unwrap_err();
        assert!(why.contains(own), "{price}: {why}");
    }
    // A stop that becomes a market order has no stop_limit.
    let market_stops = plugin("market", true);
    let mut line = pair();
    line.as_object_mut().unwrap().remove("stop_limit");
    for (price, own) in [("stop_price", "the-stop"), ("target_price", "the-target")] {
        assert_eq!(send(&line, &market_stops), Ok(()));
        let why = send(&with(line.clone(), price, json!("-3")), &market_stops).unwrap_err();
        assert!(why.contains(own), "{price}: {why}");
    }
}

#[test]
fn probe_protective_set_shapes_the_document_forbids_are_refused() {
    let mut failures = Vec::new();
    for removed in [
        "stop_price",
        "stop_limit",
        "target_price",
        "stop_id",
        "target_id",
    ] {
        let mut line = pair();
        line.as_object_mut().unwrap().remove(removed);
        if send(&line, &plugin("limit", true)).is_ok() {
            failures.push(format!("accepted without {removed}"));
        }
    }
    if send(&pair(), &plugin("limit", false)).is_ok() {
        failures.push("two ids accepted without linked_exits".into());
    }
    if send(&pair(), &plugin("market", true)).is_ok() {
        failures.push("stop_limit accepted where stops become market orders".into());
    }
    let empty = json!({"type": "protect_place", "symbol": "W", "side": "sell", "quantity": "1"});
    if send(&empty, &plugin("limit", true)).is_ok() {
        failures.push("a set without any order accepted".into());
    }
    assert_all(failures);
}

#[test]
fn probe_execution_decimal_spellings() {
    let execution = plugin("limit", true);
    let mut failures = Vec::new();
    for (line, prices) in priced_messages() {
        for price in prices.into_iter().chain(["quantity"]) {
            if line.get(price).is_none() {
                continue;
            }
            for value in [
                json!("1_000"),
                json!("1_"),
                json!("0.1_5"),
                json!("1e3"),
                json!("1E3"),
                json!(" 5"),
                json!("5 "),
                json!(""),
                json!("."),
                json!("+"),
                json!("1,5"),
                json!("1.2.3"),
                json!("0x10"),
                json!("NaN"),
                json!("Infinity"),
                json!("\u{665}"),
                json!("\u{ff15}"),
                json!(5),
                json!(5.5),
                json!(true),
                json!(["5"]),
                json!({"v": "5"}),
            ] {
                let bad = with(line.clone(), price, value.clone());
                match send(&bad, &execution) {
                    Err(why) if why.starts_with("parse:") => {}
                    other => failures.push(format!("{price}={value}: {other:?}")),
                }
            }
        }
    }
    assert_all(failures);
}

/// Observation: three spellings the document does not mention are read as numbers.
#[test]
fn observed_plus_and_bare_point_spellings_are_accepted() {
    for (text, value) in [
        ("+5", Decimal::from(5)),
        (".5", Decimal::new(5, 1)),
        ("5.", Decimal::from(5)),
        ("005", Decimal::from(5)),
    ] {
        let msg: HostToPluginMsg =
            serde_json::from_value(with(limit(), "price", json!(text))).unwrap();
        let HostToPluginMsg::OrderPlace(order) = msg else {
            panic!("not an order");
        };
        assert_eq!(order.price, Some(value), "{text}");
    }
}

#[test]
fn probe_one_id_for_both_orders_of_a_set_is_refused() {
    let same = with(pair(), "target_id", json!("the-stop"));
    assert!(send(&same, &plugin("limit", true)).is_err());
}

/// Observation: two ids that differ only by padding pass as two orders.
#[test]
fn observed_ids_that_differ_only_by_padding_pass_as_two_orders() {
    let padded = with(pair(), "target_id", json!("the-stop "));
    assert_eq!(send(&padded, &plugin("limit", true)), Ok(()));
}

/// Observation: the document limits a decimal to 28 places and says nothing of
/// its length, yet 28 places after a six-digit price are refused.
#[test]
fn observed_twenty_eight_places_are_refused_after_a_long_whole_part() {
    let text = "168050.3333333333333333333333333333";
    assert_eq!(text.split('.').nth(1).map(str::len), Some(28));
    let line = with(
        with(report(), "avg_price", json!(text)),
        "type",
        json!("order_report"),
    );
    assert!(serde_json::from_value::<PluginToHostMsg>(line).is_err());
    let line = with(limit(), "price", json!(text));
    assert!(send(&line, &plugin("limit", true)).is_err());
}

/// Observation: `order_amend` may carry a `stop_limit` to a plugin whose stops
/// become market orders; `order_place` and `protect_place` may not.
#[test]
fn observed_amend_ignores_the_declared_stop_style() {
    let line = json!({"type": "order_amend", "request": 1, "id": "k-1", "stop_limit": "7"});
    assert_eq!(send(&line, &plugin("market", true)), Ok(()));
    assert!(send(&stop_with_limit(), &plugin("market", true)).is_err());
}

#[test]
fn probe_amend_needs_a_price() {
    let line = json!({"type": "order_amend", "request": 1, "id": "k-1"});
    assert!(send(&line, &plugin("limit", true)).is_err());
    let nulls = json!({"type": "order_amend", "request": 1, "id": "k-1",
        "price": null, "stop_price": null, "stop_limit": null});
    assert!(send(&nulls, &plugin("limit", true)).is_err());
}

fn report() -> Value {
    json!({"id": "k-1", "own": true, "symbol": "WINZ26", "side": "buy", "kind": "limit",
        "role": "entry", "status": "working", "quantity": "1", "filled": "0", "price": "5"})
}

#[test]
fn probe_own_reports_need_an_id_alone_and_inside_a_snapshot() {
    for (own, id, good) in [
        (true, json!("k-1"), true),
        (true, json!("\u{e7}"), true),
        (true, json!(""), false),
        (true, json!(" \t"), false),
        (true, json!("\u{a0}"), false),
        (true, json!(null), false),
        (false, json!(null), true),
        (false, json!(""), true),
    ] {
        let fields = with(with(report(), "id", id), "own", json!(own));
        let alone: OrderReport = serde_json::from_value(fields.clone()).unwrap();
        assert_eq!(alone.validate().is_ok(), good, "{fields}");
        let typed = with(fields.clone(), "type", json!("order_report"));
        let PluginToHostMsg::OrderReport(message) = serde_json::from_value(typed).unwrap() else {
            panic!("not a report");
        };
        assert_eq!(message.validate().is_ok(), good, "{fields}");
        let snapshot = json!({"type": "exec_snapshot", "request": 1, "symbol": "WINZ26",
            "orders": [report(), fields], "position":
            {"symbol": "WINZ26", "net": "0", "inferred": false}, "complete": true});
        let PluginToHostMsg::ExecSnapshot { orders, .. } =
            serde_json::from_value(snapshot).unwrap()
        else {
            panic!("not a snapshot");
        };
        assert!(orders[0].validate().is_ok());
        assert_eq!(orders[1].validate().is_ok(), good);
    }
}

/// Observation: a flatten's closing order without the id the document requires.
#[test]
fn observed_a_closing_order_without_an_id_passes() {
    let mut line = with(with(report(), "own", json!(false)), "role", json!("close"));
    line.as_object_mut().unwrap().remove("id");
    let closing: OrderReport = serde_json::from_value(line).unwrap();
    assert!(closing.validate().is_ok());
}

#[test]
fn probe_report_and_position_decimals_are_exact_strings() {
    for field in ["quantity", "filled", "avg_price", "price", "stop_price"] {
        for value in [
            json!(1),
            json!("1_0"),
            json!("1e3"),
            json!(" 5"),
            json!("0.00000000000000000000000000001"),
        ] {
            let bad = with(report(), field, value);
            assert!(
                serde_json::from_value::<OrderReport>(bad.clone()).is_err(),
                "{bad}"
            );
            let typed = with(bad, "type", json!("order_report"));
            assert!(
                serde_json::from_value::<PluginToHostMsg>(typed.clone()).is_err(),
                "{typed}"
            );
        }
    }
    for value in [json!(1), json!("1_0"), json!("1e3")] {
        let bad =
            json!({"type": "position_report", "symbol": "W", "net": value, "inferred": false});
        assert!(serde_json::from_value::<PluginToHostMsg>(bad).is_err());
    }
}

#[test]
fn probe_only_filled_cancelled_rejected_expired_are_final() {
    for (name, last) in [
        ("queued", false),
        ("working", false),
        ("partially_filled", false),
        ("unknown", false),
        ("filled", true),
        ("cancelled", true),
        ("rejected", true),
        ("expired", true),
    ] {
        let status: OrderStatus = serde_json::from_value(json!(name)).unwrap();
        assert_eq!(status.is_final(), last, "{name}");
    }
}

#[test]
fn probe_a_last_price_too_long_is_refused_by_execution_and_rounded_by_market_data() {
    let long = "1.23456789012345678901234567890123";
    let line = json!({"type": "quote_reference", "symbol": "WINZ26", "last": long}).to_string();
    assert!(serde_json::from_str::<ExecutionQuote>(&line).is_err());
    let PluginToHostMsg::QuoteReference { last, .. } = serde_json::from_str(&line).unwrap() else {
        panic!("not a quote");
    };
    assert_eq!(
        last.unwrap().to_string(),
        "1.2345678901234567890123456789",
        "market data rounds"
    );
}

#[test]
fn probe_execution_quote_holds_last_to_the_execution_rule() {
    let read = |last: &str| {
        serde_json::from_str::<ExecutionQuote>(&format!(
            r#"{{"type":"quote_reference","symbol":"W","open":1.5,"last":{last}}}"#
        ))
    };
    assert_eq!(read("\"5\"").unwrap().last, Some(Decimal::from(5)));
    assert_eq!(read("null").unwrap().last, None);
    for bad in [
        "5",
        "5.5",
        "\"1_000\"",
        "\"1e3\"",
        "\" 5\"",
        "\"\"",
        "\"79228162514264337593543950336\"",
    ] {
        assert!(read(bad).is_err(), "{bad}");
    }
    let without: ExecutionQuote =
        serde_json::from_str(r#"{"type":"quote_reference","symbol":"W"}"#).unwrap();
    assert_eq!(without.last, None);
}

/// Observation: a last price of zero or below, or a blank symbol, is read.
#[test]
fn observed_execution_quote_reads_zero_negative_and_blank() {
    for (symbol, last) in [("W", "0"), ("W", "-5"), (" ", "5")] {
        let quote: ExecutionQuote =
            serde_json::from_value(json!({"symbol": symbol, "last": last})).unwrap();
        assert_eq!(quote.last.unwrap().to_string(), last);
    }
}

fn hello(execution: Option<Value>) -> String {
    let mut line = json!({"type": "hello", "protocol": 1, "plugin_id": "p", "version": "1",
        "secret": "s"});
    if let Some(value) = execution {
        line["execution"] = value;
    }
    line.to_string()
}

fn declared() -> Value {
    json!({"version": 1, "venue": "V", "stops": "limit", "linked_exits": true,
        "flatten_cancels": "own"})
}

#[test]
fn probe_null_execution_is_the_same_as_none() {
    let null: PluginToHostMsg = serde_json::from_str(&hello(Some(json!(null)))).unwrap();
    let none: PluginToHostMsg = serde_json::from_str(&hello(None)).unwrap();
    assert_eq!(null, none);
    let PluginToHostMsg::Hello { execution, .. } = &null else {
        panic!("not a hello");
    };
    assert!(execution.is_none());
    assert!(
        serde_json::to_value(&null)
            .unwrap()
            .get("execution")
            .is_none()
    );
}

#[test]
fn probe_a_malformed_execution_refuses_the_whole_hello() {
    let mut bad = vec![
        json!({}),
        json!([]),
        json!(false),
        json!(true),
        json!(0),
        json!(1),
        json!(""),
        json!("null"),
    ];
    for field in [
        "version",
        "venue",
        "stops",
        "linked_exits",
        "flatten_cancels",
    ] {
        let mut absent = declared();
        absent.as_object_mut().unwrap().remove(field);
        bad.push(absent);
        bad.push(with(declared(), field, json!(null)));
        bad.push(with(declared(), field, json!({})));
    }
    for (field, value) in [
        ("version", json!("1")),
        ("version", json!(-1)),
        ("version", json!(1.5)),
        ("version", json!(4_294_967_297_u64)),
        ("stops", json!("Limit")),
        ("stops", json!("none")),
        ("linked_exits", json!("true")),
        ("linked_exits", json!(1)),
        ("flatten_cancels", json!("none")),
        ("flatten_cancels", json!(false)),
    ] {
        bad.push(with(declared(), field, value));
    }
    let accepted: Vec<String> = bad
        .into_iter()
        .filter(|value| {
            serde_json::from_str::<PluginToHostMsg>(&hello(Some(value.clone()))).is_ok()
        })
        .map(|value| value.to_string())
        .collect();
    assert_all(accepted);
}

#[test]
fn probe_execution_version_other_than_one_parses_and_fails_validate() {
    for (version, good) in [(0, false), (1, true), (2, false), (u32::MAX, false)] {
        let line = hello(Some(with(declared(), "version", json!(version))));
        let PluginToHostMsg::Hello { execution, .. } = serde_json::from_str(&line).unwrap() else {
            panic!("not a hello");
        };
        assert_eq!(execution.unwrap().validate().is_ok(), good, "{version}");
    }
}
