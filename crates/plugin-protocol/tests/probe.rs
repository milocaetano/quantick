//! Temporary black-box probe of the public plugin contract. Not for merging.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use quantick_plugin_protocol::{
    FlattenCancels, HostToPluginMsg, OrderKind, OrderPlace, OrderRole, OrderSide, PluginDataMode,
    PluginExecution, PluginToHostMsg, ProtectPlace, StopStyle,
};
use rust_decimal::Decimal;
use serde_json::{Value, json};

const SPEC: &str = include_str!("../../../docs/plugins/PROTOCOL.md");

type Parsed = Result<Value, String>;

fn host(value: &Value) -> Parsed {
    serde_json::from_str::<HostToPluginMsg>(&value.to_string())
        .map(|msg| serde_json::to_value(&msg).unwrap())
        .map_err(|error| error.to_string())
}

fn plugin(value: &Value) -> Parsed {
    serde_json::from_str::<PluginToHostMsg>(&value.to_string())
        .map(|msg| serde_json::to_value(&msg).unwrap())
        .map_err(|error| error.to_string())
}

/// One full message of every new type: every documented field is present.
fn full_messages() -> Vec<(bool, Value)> {
    let report = json!({"id":"a-1","own":true,"venue_ref":"77","symbol":"X","side":"buy",
        "kind":"stop","role":"entry","status":"working","quantity":"3","filled":"1",
        "avg_price":"10.5","price":"11","stop_price":"10","triggered":true,"text":"t"});
    let position = json!({"symbol":"X","net":"-2","avg_price":"9.75","inferred":true});
    let mut typed_report = report.clone();
    typed_report["type"] = json!("order_report");
    let mut typed_position = position.clone();
    typed_position["type"] = json!("position_report");
    vec![
        (true, json!({"type":"exec_watch","symbol":"X"})),
        (
            true,
            json!({"type":"order_place","id":"a-1","symbol":"X","side":"sell","kind":"stop",
                "role":"close","quantity":"3","price":"1","stop_price":"2","stop_limit":"3"}),
        ),
        (
            true,
            json!({"type":"protect_place","stop_id":"s","target_id":"t","symbol":"X",
                "side":"sell","quantity":"3","stop_price":"2","stop_limit":"1",
                "target_price":"9"}),
        ),
        (
            true,
            json!({"type":"order_amend","request":18_446_744_073_709_551_615_u64,"id":"a-1",
                "price":"1","stop_price":"2","stop_limit":"3"}),
        ),
        (true, json!({"type":"order_cancel","request":1,"id":"a-1"})),
        (true, json!({"type":"flatten","request":2,"symbol":"X"})),
        (
            true,
            json!({"type":"exec_snapshot_request","request":3,"symbol":"X"}),
        ),
        (
            false,
            json!({"type":"exec_account","login":18_446_744_073_709_551_615_u64,"server":"s",
                "company":"c","trade_mode":"real","margin_mode":"hedging","balance":"-0.01",
                "currency":"BRL"}),
        ),
        (
            false,
            json!({"type":"exec_link","up":false,"sentence":"down"}),
        ),
        (
            false,
            json!({"type":"exec_status","entries":"blocked","sentence":"no"}),
        ),
        (false, typed_report),
        (false, typed_position),
        (
            false,
            json!({"type":"request_result","request":1,"ok":false,"text":"t"}),
        ),
        (
            false,
            json!({"type":"exec_snapshot","request":3,"symbol":"X","orders":[report],
                "position":position,"complete":false}),
        ),
    ]
}

fn parse(to_plugin: bool, value: &Value) -> Parsed {
    if to_plugin {
        host(value)
    } else {
        plugin(value)
    }
}

/// Every JSON pointer in `value` whose final key is in `keys`.
fn pointers(value: &Value, keys: &[&str]) -> Vec<String> {
    fn walk(value: &Value, at: &str, keys: &[&str], out: &mut Vec<String>) {
        match value {
            Value::Object(map) => {
                for (key, inner) in map {
                    let path = format!("{at}/{key}");
                    if keys.contains(&key.as_str()) {
                        out.push(path.clone());
                    }
                    walk(inner, &path, keys, out);
                }
            }
            Value::Array(items) => {
                for (index, inner) in items.iter().enumerate() {
                    walk(inner, &format!("{at}/{index}"), keys, out);
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(value, "", keys, &mut out);
    out
}

fn with(value: &Value, pointer: &str, new: Value) -> Value {
    let mut changed = value.clone();
    *changed.pointer_mut(pointer).unwrap() = new;
    changed
}

const DECIMALS: &[&str] = &[
    "quantity",
    "price",
    "stop_price",
    "stop_limit",
    "target_price",
    "balance",
    "filled",
    "avg_price",
    "net",
];

fn doc_examples() -> Vec<Value> {
    SPEC.lines()
        .filter(|line| line.starts_with("{\"type\""))
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

// ---------------------------------------------------------------- hello

fn assert_market_data_hello(line: &str, id: &str, mode: PluginDataMode) {
    let sent: Value = serde_json::from_str(line).unwrap();
    let PluginToHostMsg::Hello {
        protocol,
        plugin_id,
        version,
        secret,
        data_mode,
        capabilities,
        execution,
    } = serde_json::from_str(line).unwrap()
    else {
        panic!("not a hello: {line}");
    };
    assert_eq!((protocol, plugin_id.as_str(), data_mode), (1, id, mode));
    assert_eq!(sent["version"], json!(version));
    assert_eq!(sent["secret"], json!(secret));
    assert_eq!(
        sent["capabilities"],
        serde_json::to_value(capabilities).unwrap()
    );
    assert!(execution.is_none());
    assert_eq!(
        plugin(&sent).unwrap(),
        sent,
        "re-encoding changed the hello"
    );
}

/// The same two lines, written out from each plugin's source.
#[test]
fn hello_as_each_plugin_source_writes_it_reads_unchanged() {
    let cedro = r#"{"type":"hello","protocol":1,"plugin_id":"cedro-crystal","version":"0.1.0","secret":"s","data_mode":"unknown","capabilities":{"book_capture":true,"history_paging":false,"traded_volume":true,"deal_counter":true,"ohlcv_history":true,"ohlcv_aggressor_split":false,"native_candle_intervals":true,"order_routing":false}}"#;
    assert_market_data_hello(cedro, "cedro-crystal", PluginDataMode::Unknown);
    let mt5 = r#"{"type": "hello", "protocol": 1, "plugin_id": "metatrader5", "version": "0.1.0", "secret": "s", "data_mode": "realtime", "capabilities": {"book_capture": true, "history_paging": true, "traded_volume": true, "deal_counter": true, "ohlcv_history": true, "ohlcv_aggressor_split": false, "native_candle_intervals": false, "order_routing": false}}"#;
    assert_market_data_hello(mt5, "metatrader5", PluginDataMode::Realtime);
}

/// Runs only on the Linux CI runner: starts each shipped market-data plugin
/// against a listener of this test and reads the first line it really sends.
#[cfg(target_os = "linux")]
#[test]
fn hello_recorded_live_from_both_shipped_plugins_reads_unchanged() {
    use std::io::{BufRead as _, BufReader};
    use std::net::TcpListener;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    if std::env::var_os("CI").is_none() {
        return;
    }
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
    let scratch = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("probe-hello");
    std::fs::create_dir_all(&scratch).unwrap();
    let secret = scratch.join("secret");
    std::fs::write(&secret, "probe-secret").unwrap();
    let target = scratch.join("target");
    let built = Command::new(env!("CARGO"))
        .args(["build", "--locked", "--manifest-path"])
        .arg(format!("{root}/plugins/cedro/Cargo.toml"))
        .env("CARGO_TARGET_DIR", &target)
        .env_remove("RUSTFLAGS")
        .status()
        .unwrap();
    assert!(built.success());
    let record = |program: &str, first: Option<String>| {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let mut child = Command::new(program)
            .args(first)
            .args(["--host", "127.0.0.1", "--port", &port.to_string()])
            .arg("--secret-file")
            .arg(&secret)
            .env_remove("CEDRO_USER")
            .env_remove("CEDRO_PASSWORD")
            .env("HOME", &scratch)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let start = Instant::now();
        let stream = loop {
            match listener.accept() {
                Ok((stream, _)) => break stream,
                Err(_) if start.elapsed() < Duration::from_secs(30) => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(error) => panic!("{program} never dialled: {error}"),
            }
        };
        stream.set_nonblocking(false).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(30)))
            .unwrap();
        let mut line = String::new();
        BufReader::new(stream).read_line(&mut line).unwrap();
        let _ = child.kill();
        let _ = child.wait();
        line
    };
    let cedro = record(
        target.join("debug/quantick-plugin-cedro").to_str().unwrap(),
        None,
    );
    let mt5 = record(
        "python3",
        Some(format!("{root}/plugins/metatrader/quantick_plugin_mt5.py")),
    );
    let _ = std::fs::remove_dir_all(&scratch);
    assert_market_data_hello(&cedro, "cedro-crystal", PluginDataMode::Unknown);
    assert_market_data_hello(&mt5, "metatrader5", PluginDataMode::Realtime);
}

#[test]
fn hello_minimal_and_with_unknown_fields_stays_harmless() {
    let minimal = json!({"type":"hello","protocol":1,"plugin_id":"p","version":"1","secret":"s"});
    let base = plugin(&minimal).unwrap();
    assert!(base.get("execution").is_none());
    let mut extra = minimal.clone();
    extra["future"] = json!({"a":[1, null]});
    extra["capabilities"] = json!({"time_travel": true});
    assert_eq!(plugin(&extra).unwrap(), base);
}

#[test]
fn hello_with_an_unreadable_execution_is_refused_whole() {
    let good = json!({"version":1,"venue":"V","stops":"market","linked_exits":false,
        "flatten_cancels":"all"});
    let hello = |execution: Value| {
        json!({"type":"hello","protocol":1,"plugin_id":"p","version":"1","secret":"s",
            "execution":execution})
    };
    let read = plugin(&hello(good.clone())).unwrap();
    assert_eq!(read["execution"], good);
    for key in good.as_object().unwrap().keys() {
        let mut missing = good.clone();
        missing.as_object_mut().unwrap().remove(key);
        assert!(plugin(&hello(missing)).is_err(), "accepted without {key}");
    }
    for bad in [json!(true), json!("yes"), json!([]), json!({}), json!(1)] {
        assert!(plugin(&hello(bad.clone())).is_err(), "accepted {bad}");
    }
    for (key, bad) in [
        ("version", json!("1")),
        ("version", json!(-1)),
        ("version", json!(1.5)),
        ("stops", json!("Market")),
        ("stops", json!("stop")),
        ("linked_exits", json!("true")),
        ("linked_exits", json!(1)),
        ("flatten_cancels", json!("none")),
    ] {
        let changed = with(&good, &format!("/{key}"), bad.clone());
        assert!(plugin(&hello(changed)).is_err(), "accepted {key}={bad}");
    }
}

/// Current behaviour, not a documented rule: `null` reads as no execution.
#[test]
fn observed_hello_execution_null_reads_as_absent() {
    let hello = json!({"type":"hello","protocol":1,"plugin_id":"p","version":"1","secret":"s",
        "execution":null});
    assert!(plugin(&hello).unwrap().get("execution").is_none());
}

// ------------------------------------------------------------- examples

#[test]
fn every_documented_example_round_trips() {
    let examples = doc_examples();
    let documented = SPEC.matches("\n{\"type\":").count();
    assert_eq!(examples.len(), documented);
    assert!(examples.len() >= 25, "only {} examples", examples.len());
    for example in &examples {
        let (as_host, as_plugin) = (host(example), plugin(example));
        assert_ne!(as_host.is_ok(), as_plugin.is_ok(), "{example}");
        let back = as_host.or(as_plugin).unwrap();
        for (key, value) in example.as_object().unwrap() {
            assert_eq!(back.get(key), Some(value), "{key} of {example}");
        }
        let is_new = !matches!(
            example["type"].as_str().unwrap(),
            "hello" | "quote_reference"
        );
        if is_new {
            assert_eq!(&back, example);
        }
    }
    println!("{} documented examples", examples.len());
}

#[test]
fn documented_order_examples_pass_the_validators() {
    let examples = doc_examples();
    let execution: PluginExecution =
        serde_json::from_value(examples[0]["execution"].clone()).unwrap();
    let mut checked = 0;
    for example in examples {
        match serde_json::from_value::<HostToPluginMsg>(example) {
            Ok(HostToPluginMsg::OrderPlace(order)) => order.validate(&execution).unwrap(),
            Ok(HostToPluginMsg::ProtectPlace(set)) => set.validate(&execution).unwrap(),
            _ => continue,
        }
        checked += 1;
    }
    assert_eq!(checked, 3);
}

/// Field name and whether it is optional, per type, as one spec table says.
fn spec_table(heading: &str) -> Vec<(String, Vec<(String, bool)>)> {
    let section = SPEC.split(heading).nth(1).unwrap();
    let section = section.split("\n#").next().unwrap();
    section
        .lines()
        .filter(|line| line.starts_with("| `") && !line.starts_with("| `type`"))
        .map(|line| {
            let line = line.replace("\\|", "/");
            let cells: Vec<&str> = line.split('|').collect();
            let name = cells[1].trim().trim_matches('`').to_owned();
            let fields = cells[2]
                .split('`')
                .skip(1)
                .step_by(2)
                .map(|field| {
                    let field = field.split(':').next().unwrap();
                    (field.trim_end_matches('?').to_owned(), field.ends_with('?'))
                })
                .collect();
            (name, fields)
        })
        .collect()
}

#[test]
fn every_documented_type_exists_in_its_direction() {
    let mut seen = 0;
    for (heading, to_plugin) in [
        ("### Host → Plugin", true),
        ("### Core → Plugin", true),
        ("### Plugin → Host", false),
        ("### Plugin → Core", false),
    ] {
        for (name, _) in spec_table(heading) {
            let error = parse(to_plugin, &json!({"type":name}))
                .err()
                .unwrap_or_default();
            assert!(!error.contains("unknown variant"), "{name}: {error}");
            seen += 1;
        }
    }
    assert!(seen >= 38, "{seen} types");
    for to_plugin in [true, false] {
        let error = parse(to_plugin, &json!({"type":"order_teleport"})).unwrap_err();
        assert!(error.contains("unknown variant"), "{error}");
    }
}

/// The spec's `field?` marks, held against the types one field at a time.
#[test]
fn documented_fields_are_required_or_optional_as_marked() {
    let mut specs = spec_table("### Core → Plugin");
    specs.extend(spec_table("### Plugin → Core"));
    let mut checked = 0;
    for (to_plugin, message) in full_messages() {
        assert_eq!(parse(to_plugin, &message).as_ref(), Ok(&message));
        let name = message["type"].as_str().unwrap();
        let (_, fields) = specs.iter().find(|(spec, _)| spec == name).unwrap();
        let mut documented: Vec<&str> = fields.iter().map(|(field, _)| field.as_str()).collect();
        documented.push("type");
        documented.sort_unstable();
        let mut present: Vec<&String> = message.as_object().unwrap().keys().collect();
        present.sort_unstable();
        assert_eq!(present, documented, "{name}");
        for (field, optional) in fields {
            let mut without = message.clone();
            without.as_object_mut().unwrap().remove(field);
            let read = parse(to_plugin, &without);
            assert_eq!(read.is_ok(), *optional, "{name}.{field}: {read:?}");
            if *optional {
                assert_eq!(read.unwrap(), without, "{name}.{field}");
            }
            checked += 1;
        }
    }
    assert!(checked > 50, "{checked}");
}

#[test]
fn unknown_fields_anywhere_in_a_new_message_change_nothing() {
    fn salt(value: &mut Value) {
        match value {
            Value::Object(map) => {
                map.values_mut().for_each(salt);
                map.insert("zz_future".to_owned(), json!({"deep":[1.5, null, "x"]}));
            }
            Value::Array(items) => items.iter_mut().for_each(salt),
            _ => {}
        }
    }
    for (to_plugin, message) in full_messages() {
        let mut salted = message.clone();
        salt(&mut salted);
        assert_eq!(parse(to_plugin, &salted), Ok(message));
    }
}

#[test]
fn a_field_given_twice_is_refused() {
    let order = |tail: &str| {
        format!(
            r#"{{"type":"order_place","id":"a","symbol":"X","side":"buy","kind":"market","role":"entry","quantity":"1"{tail}}}"#
        )
    };
    assert!(serde_json::from_str::<HostToPluginMsg>(&order("")).is_ok());
    for tail in [
        r#","quantity":"100""#,
        r#","side":"sell""#,
        r#","id":"b""#,
        r#","price":"1","price":"2""#,
    ] {
        let read = serde_json::from_str::<HostToPluginMsg>(&order(tail));
        assert!(read.is_err(), "{tail}: {read:?}");
    }
}

// ------------------------------------------------------------- decimals

#[test]
fn every_new_decimal_refuses_a_number_and_anything_not_a_plain_decimal() {
    let bad = [
        json!(5),
        json!(5.5),
        json!(-1),
        json!(0),
        json!(1e3),
        json!(true),
        json!([]),
        json!({"0":"5"}),
        json!(""),
        json!(" 5"),
        json!("5 "),
        json!("NaN"),
        json!("inf"),
        json!("0x10"),
        json!("1e3"),
        json!("1,5"),
        json!("1.2.3"),
        json!("-"),
        json!("."),
        json!("--1"),
        json!("\u{0665}"),
    ];
    let mut fields = 0;
    for (to_plugin, message) in full_messages() {
        for pointer in pointers(&message, DECIMALS) {
            fields += 1;
            for value in &bad {
                let read = parse(to_plugin, &with(&message, &pointer, value.clone()));
                assert!(read.is_err(), "{}{pointer} took {value}", message["type"]);
            }
        }
    }
    assert_eq!(fields, 26);
}

/// `text` without leading zeros, trailing fraction zeros, or a minus on zero.
fn canonical(text: &str) -> String {
    let (sign, digits) = match text.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", text),
    };
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    let whole = whole.trim_start_matches('0');
    let fraction = fraction.trim_end_matches('0');
    if whole.is_empty() && fraction.is_empty() {
        return "0".to_owned();
    }
    format!("{sign}{whole}.{fraction}")
}

#[test]
fn a_decimal_of_any_length_is_exact_or_refused() {
    let mut texts: Vec<String> = [
        "79228162514264337593543950335",
        "79228162514264337593543950336",
        "-79228162514264337593543950335",
        "7.9228162514264337593543950335",
        "7.9228162514264337593543950336",
        "0.0000000000000000000000000001",
        "0.00000000000000000000000000001",
        "0.00000000000000000000000000005",
        "0.1234567890123456789012345678",
        "0.12345678901234567890123456789",
        "168000.0000000000000000000000000000001",
        "9999999999999999.9999999999999999999",
        "99999999999999999999999999999999",
        "2.50",
        "-0",
        "0.0000",
    ]
    .map(str::to_owned)
    .to_vec();
    let mut state = 0x1234_5678_9ABC_DEF1_u64;
    let mut next = |bound: u64| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state % bound
    };
    for _ in 0..20_000 {
        let (whole, fraction) = (1 + next(33), next(34));
        let mut text = String::new();
        if next(3) == 0 {
            text.push('-');
        }
        for _ in 0..whole {
            text.push(char::from(b'0' + next(10) as u8));
        }
        if fraction > 0 {
            text.push('.');
            for _ in 0..fraction {
                text.push(char::from(b'0' + next(10) as u8));
            }
        }
        texts.push(text);
    }
    let (mut exact, mut refused) = (0, 0);
    for text in &texts {
        let message = json!({"type":"position_report","symbol":"X","net":text,"avg_price":text,
            "inferred":false});
        match plugin(&message) {
            Ok(back) => {
                for key in ["net", "avg_price"] {
                    let read = back[key].as_str().unwrap();
                    assert_eq!(canonical(read), canonical(text), "{key} was rounded");
                }
                exact += 1;
            }
            Err(_) => refused += 1,
        }
    }
    println!("{exact} exact, {refused} refused");
    assert!(exact > 3_000 && refused > 3_000, "{exact} / {refused}");
    for limit in [
        "79228162514264337593543950336",
        "0.00000000000000000000000000001",
    ] {
        let place = json!({"type":"order_place","id":"a","symbol":"X","side":"buy",
            "kind":"limit","role":"entry","quantity":"1","price":limit});
        assert!(host(&place).is_err(), "{limit}");
    }
}

/// The older messages are outside the string-only rule. This records that a
/// too-long price there is rounded, also in the `quote_reference` an execution
/// plugin sends.
#[test]
fn observed_quote_reference_still_rounds_a_too_long_price() {
    let text = "168050.12345678901234567890123456789";
    let quote = json!({"type":"quote_reference","symbol":"X","last":text});
    let read = plugin(&quote).unwrap();
    assert_ne!(canonical(read["last"].as_str().unwrap()), canonical(text));
}

/// Current behaviour, not a documented rule.
#[test]
fn observed_digit_separator_is_read() {
    let report = json!({"type":"position_report","symbol":"X","net":"1_000","inferred":false});
    assert_eq!(plugin(&report).unwrap()["net"], json!("1000"));
}

// ---------------------------------------------------------------- enums

#[test]
fn every_enum_takes_its_documented_words_and_no_other() {
    let words: &[(&str, &[&str])] = &[
        ("side", &["buy", "sell"]),
        ("kind", &["market", "limit", "stop"]),
        ("role", &["entry", "close", "stop", "target"]),
        (
            "status",
            &[
                "queued",
                "working",
                "partially_filled",
                "filled",
                "cancelled",
                "rejected",
                "expired",
                "unknown",
            ],
        ),
        ("trade_mode", &["demo", "contest", "real", "unknown"]),
        (
            "margin_mode",
            &["netting", "exchange", "hedging", "unknown"],
        ),
        ("entries", &["allowed", "blocked"]),
    ];
    let every: Vec<&str> = words
        .iter()
        .flat_map(|(_, words)| words.iter().copied())
        .collect();
    let mut fields = 0;
    for (to_plugin, message) in full_messages() {
        for (key, accepted) in words {
            for pointer in pointers(&message, &[key]) {
                fields += 1;
                for word in *accepted {
                    let changed = with(&message, &pointer, json!(word));
                    assert_eq!(parse(to_plugin, &changed).as_ref(), Ok(&changed));
                }
                let mut wrong: Vec<Value> = every
                    .iter()
                    .filter(|word| !accepted.contains(word))
                    .map(|word| json!(word))
                    .collect();
                for word in *accepted {
                    wrong.push(json!(word.to_uppercase()));
                    wrong.push(json!(format!("{word} ")));
                }
                wrong.extend([
                    json!(""),
                    json!("canceled"),
                    json!("PartiallyFilled"),
                    json!("partially-filled"),
                    json!("new_word"),
                    json!(0),
                ]);
                for word in wrong {
                    let read = parse(to_plugin, &with(&message, &pointer, word.clone()));
                    assert!(read.is_err(), "{}{pointer} took {word}", message["type"]);
                }
            }
        }
    }
    assert_eq!(fields, 15);
}

// ----------------------------------------------------------- validators

fn venue(stops: StopStyle, linked_exits: bool) -> PluginExecution {
    PluginExecution {
        version: 1,
        venue: "V".to_owned(),
        stops,
        linked_exits,
        flatten_cancels: FlattenCancels::Own,
    }
}

fn bit(mask: u32, index: u32) -> bool {
    mask & (1 << index) != 0
}

fn price(present: bool) -> Option<Decimal> {
    present.then_some(Decimal::ONE_HUNDRED)
}

#[test]
fn order_place_validator_accepts_exactly_the_documented_combinations() {
    let (mut accepted, mut total) = (0, 0);
    for stops in [StopStyle::Market, StopStyle::Limit] {
        for kind in [OrderKind::Market, OrderKind::Limit, OrderKind::Stop] {
            for role in [
                OrderRole::Entry,
                OrderRole::Close,
                OrderRole::Stop,
                OrderRole::Target,
            ] {
                for mask in 0..8 {
                    let order = OrderPlace {
                        id: "a".to_owned(),
                        symbol: "X".to_owned(),
                        side: OrderSide::Buy,
                        kind,
                        role,
                        quantity: Decimal::ONE,
                        price: price(bit(mask, 0)),
                        stop_price: price(bit(mask, 1)),
                        stop_limit: price(bit(mask, 2)),
                    };
                    let prices = match (kind, stops) {
                        (OrderKind::Market, _) => 0b000,
                        (OrderKind::Limit, _) => 0b001,
                        (OrderKind::Stop, StopStyle::Market) => 0b010,
                        (OrderKind::Stop, StopStyle::Limit) => 0b110,
                    };
                    let right =
                        mask == prices && (role == OrderRole::Entry || role == OrderRole::Close);
                    let verdict = order.validate(&venue(stops, true));
                    assert_eq!(verdict.is_ok(), right, "{order:?} {stops:?}: {verdict:?}");
                    accepted += usize::from(right);
                    total += 1;
                }
            }
        }
    }
    assert_eq!((accepted, total), (12, 192));
}

#[test]
fn protect_place_validator_accepts_exactly_the_documented_combinations() {
    let (mut accepted, mut total) = (0, 0);
    for stops in [StopStyle::Market, StopStyle::Limit] {
        for linked in [false, true] {
            for same_id in [false, true] {
                for mask in 0..32 {
                    let (stop, target) = (bit(mask, 0), bit(mask, 1));
                    let set = ProtectPlace {
                        stop_id: stop.then(|| "a".to_owned()),
                        target_id: target.then(|| if same_id { "a" } else { "b" }.to_owned()),
                        symbol: "X".to_owned(),
                        side: OrderSide::Sell,
                        quantity: Decimal::ONE,
                        stop_price: price(bit(mask, 2)),
                        stop_limit: price(bit(mask, 3)),
                        target_price: price(bit(mask, 4)),
                    };
                    let right = (stop || target)
                        && bit(mask, 2) == stop
                        && bit(mask, 3) == (stop && stops == StopStyle::Limit)
                        && bit(mask, 4) == target
                        && !(stop && target && (same_id || !linked));
                    let verdict = set.validate(&venue(stops, linked));
                    assert_eq!(verdict.is_ok(), right, "{set:?} {stops:?}: {verdict:?}");
                    accepted += usize::from(right);
                    total += 1;
                }
            }
        }
    }
    assert_eq!((accepted, total), (18, 256));
}

#[test]
fn validators_refuse_blank_ids_and_quantities_not_above_zero() {
    let market = |id: &str, quantity: &str| OrderPlace {
        id: id.to_owned(),
        symbol: "X".to_owned(),
        side: OrderSide::Buy,
        kind: OrderKind::Market,
        role: OrderRole::Entry,
        quantity: quantity.parse().unwrap(),
        price: None,
        stop_price: None,
        stop_limit: None,
    };
    let protect = |stop: &str, target: &str, quantity: &str| ProtectPlace {
        stop_id: Some(stop.to_owned()),
        target_id: Some(target.to_owned()),
        symbol: "X".to_owned(),
        side: OrderSide::Sell,
        quantity: quantity.parse().unwrap(),
        stop_price: Some(Decimal::ONE),
        stop_limit: None,
        target_price: Some(Decimal::TEN),
    };
    let venue = venue(StopStyle::Market, true);
    assert!(market("a", "0.0001").validate(&venue).is_ok());
    assert!(protect("a", "b", "0.0001").validate(&venue).is_ok());
    for quantity in ["0", "0.000", "-0", "-1", "-0.0001"] {
        assert!(
            market("a", quantity).validate(&venue).is_err(),
            "{quantity}"
        );
        assert!(
            protect("a", "b", quantity).validate(&venue).is_err(),
            "{quantity}"
        );
    }
    for blank in ["", " ", "\t\n", "\u{a0}"] {
        assert!(market(blank, "1").validate(&venue).is_err(), "{blank:?}");
        assert!(
            protect(blank, "b", "1").validate(&venue).is_err(),
            "{blank:?}"
        );
        assert!(
            protect("a", blank, "1").validate(&venue).is_err(),
            "{blank:?}"
        );
    }
}

/// Current behaviour the validators' documentation does not promise to catch.
#[test]
fn observed_validators_pass_a_zero_or_negative_price_and_an_empty_symbol() {
    let order = |symbol: &str, price: Decimal| OrderPlace {
        id: "a".to_owned(),
        symbol: symbol.to_owned(),
        side: OrderSide::Buy,
        kind: OrderKind::Limit,
        role: OrderRole::Entry,
        quantity: Decimal::ONE,
        price: Some(price),
        stop_price: None,
        stop_limit: None,
    };
    let venue = venue(StopStyle::Limit, true);
    assert!(order("X", Decimal::ZERO).validate(&venue).is_ok());
    assert!(order("X", Decimal::NEGATIVE_ONE).validate(&venue).is_ok());
    assert!(order("", Decimal::ONE).validate(&venue).is_ok());
}

// ----------------------------------------------------- older messages

#[test]
fn market_data_messages_still_take_a_number_or_a_string() {
    let trade = |price: Value| {
        json!({"type":"trade","symbol":"X","trade":{"timestamp_ms":1,"price":price,
            "quantity":"2"}})
    };
    let read = |value: &Value| plugin(value).unwrap()["trade"]["price"].clone();
    assert_eq!(read(&trade(json!("168050.5"))), json!("168050.5"));
    assert_eq!(read(&trade(json!(168_050.5))), json!("168050.5"));
    assert_eq!(read(&trade(json!(168_050))), json!("168050"));
}
