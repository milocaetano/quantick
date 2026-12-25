//! Shared by the wire's integration tests and, as `wire_checks`, by the tests
//! `define_capability!` emits: a deterministic sampler that builds a value out
//! of a type's own published JSON Schema, and the checks every public wire
//! type gets.
//!
//! The sampler reads only the schema, so it needs no knowledge of a type's
//! fields; a type that gains a field, a variant or a bound is sampled with it.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use proptest::prelude::*;
use quantick_control::schema::{
    Compatibility, CompiledSchema, SchemaDirection, compare_schemas, generated_schema,
    validate_schema,
};
use schemars::JsonSchema;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

/// The choices that steer a sample: each draw reads the next byte, wrapping,
/// and an empty list always takes the first option and the smallest value.
#[derive(Debug, Clone, Default)]
pub struct Choices {
    bytes: Vec<u8>,
    at: usize,
}

impl Choices {
    pub fn new(bytes: Vec<u8>) -> Self {
        Self { bytes, at: 0 }
    }

    fn next(&mut self) -> usize {
        if self.bytes.is_empty() {
            return 0;
        }
        let byte = self.bytes[self.at % self.bytes.len()];
        self.at += 1;
        usize::from(byte)
    }
}

/// How deep a sample nests before it takes the first branch of every choice,
/// so a recursive type ends.
const DEPTH: usize = 6;

struct Sampler<'a> {
    root: &'a Value,
    choices: Choices,
}

impl Sampler<'_> {
    fn resolve(&self, reference: &str) -> &Value {
        let path = reference.strip_prefix('#').expect("a local reference");
        self.root
            .pointer(path)
            .unwrap_or_else(|| panic!("the schema holds no {reference}"))
    }

    fn value(&mut self, schema: &Value, depth: usize) -> Value {
        let Some(object) = schema.as_object() else {
            return Value::Null;
        };
        if let Some(reference) = object.get("$ref").and_then(Value::as_str) {
            let target = self.resolve(reference).clone();
            return self.value(&target, depth + 1);
        }
        if let Some(constant) = object.get("const") {
            return constant.clone();
        }
        if let Some(options) = object.get("enum").and_then(Value::as_array) {
            return options[self.choices.next() % options.len()].clone();
        }
        if let Some(all) = object.get("allOf").and_then(Value::as_array) {
            return self.value(&all[0], depth + 1);
        }
        for key in ["oneOf", "anyOf"] {
            if let Some(branches) = object.get(key).and_then(Value::as_array) {
                let pick = if depth > DEPTH {
                    0
                } else {
                    self.choices.next() % branches.len()
                };
                return self.value(&branches[pick], depth + 1);
            }
        }
        let kind = match object.get("type") {
            Some(Value::String(kind)) => kind.as_str(),
            Some(Value::Array(kinds)) => {
                let kinds: Vec<_> = kinds.iter().filter_map(Value::as_str).collect();
                kinds[self.choices.next() % kinds.len()]
            }
            _ if object.contains_key("properties") => "object",
            _ => return json!(self.choices.next() % 3),
        };
        match kind {
            "null" => Value::Null,
            "boolean" => Value::Bool(self.choices.next() % 2 == 1),
            "integer" | "number" => self.number(object, kind == "integer"),
            "string" => self.string(object),
            "array" => self.array(object, depth),
            "object" => self.object(object, depth),
            other => panic!("a schema type this sampler does not know: {other}"),
        }
    }

    fn number(&mut self, schema: &Map<String, Value>, whole: bool) -> Value {
        let bound = |key: &str| schema.get(key).and_then(Value::as_f64);
        let (low, high) = (bound("minimum"), bound("maximum"));
        let low = low.or(bound("exclusiveMinimum").map(|bound| bound + 1.0));
        let mut number = low.unwrap_or(0.0) + (self.choices.next() % 4) as f64;
        if let Some(high) = high {
            number = number.min(high);
        }
        if whole || number.fract() == 0.0 {
            json!(number as i64)
        } else {
            json!(number)
        }
    }

    fn string(&mut self, schema: &Map<String, Value>) -> Value {
        if let Some(pattern) = schema.get("pattern").and_then(Value::as_str) {
            return Value::String(self.patterned(pattern));
        }
        let length = schema
            .get("minLength")
            .and_then(Value::as_u64)
            .map_or(1, |least| least.max(1)) as usize;
        let letter = char::from(b'a' + (self.choices.next() % 26) as u8);
        Value::String(std::iter::repeat_n(letter, length).collect())
    }

    /// A string for each pattern the wire publishes: its own scalars, a
    /// 64-bit integer and a canonical decimal, both spelt as text so no
    /// client rounds them. Any other pattern is a new scalar to teach here.
    fn patterned(&mut self, pattern: &str) -> String {
        const U64: &str = "^(0|[1-9][0-9]*)$";
        const DECIMAL: &str = "^-?(0|[1-9][0-9]*)(\\.[0-9]*[1-9])?$";
        match pattern {
            U64 => {
                ["0", "7", "4294967296", "18446744073709551615"][self.choices.next() % 4].to_owned()
            }
            DECIMAL => ["0", "-3", "12.5", "0.00000001", "-900719925474.099"]
                [self.choices.next() % 5]
                .to_owned(),
            "^(dark|light)$" => ["dark", "light"][self.choices.next() % 2].to_owned(),
            // A cursor: 21 url-safe characters, then one whose low bits are 0.
            "^[A-Za-z0-9_-]{21}[AQgw]$" => {
                let letter = char::from(b'A' + (self.choices.next() % 26) as u8);
                let tail = ["A", "Q", "g", "w"][self.choices.next() % 4];
                format!("{}{tail}", String::from(letter).repeat(21))
            }
            // A dotted lower-case identifier of two to eight parts.
            r"^[a-z][a-z0-9_]*(\.[a-z][a-z0-9_]*){1,7}$" => {
                let parts = 2 + self.choices.next() % 3;
                (0..parts)
                    .map(|n| format!("part{n}"))
                    .collect::<Vec<_>>()
                    .join(".")
            }
            "^sha256:[0-9a-f]{64}$" => {
                let digit = char::from(b"0123456789abcdef"[self.choices.next() % 16]);
                format!("sha256:{}", String::from(digit).repeat(64))
            }
            r"^[a-z][a-z0-9_]*(\.[a-z][a-z0-9_]*){0,7}$" => {
                let parts = 1 + self.choices.next() % 3;
                (0..parts)
                    .map(|n| format!("part{n}"))
                    .collect::<Vec<_>>()
                    .join(".")
            }
            // Base64 text of whole groups, padded.
            "^[A-Za-z0-9+/]*={0,2}$" => {
                ["", "AAAA", "AAA=", "AA==", "QUJDRA=="][self.choices.next() % 5].to_owned()
            }
            other => panic!("a string pattern this sampler does not know: {other}"),
        }
    }

    fn array(&mut self, schema: &Map<String, Value>, depth: usize) -> Value {
        if let Some(items) = schema.get("prefixItems").and_then(Value::as_array) {
            return Value::Array(
                items
                    .iter()
                    .map(|item| self.value(item, depth + 1))
                    .collect(),
            );
        }
        let least = schema.get("minItems").and_then(Value::as_u64).unwrap_or(0) as usize;
        let unique = schema.get("uniqueItems") == Some(&Value::Bool(true));
        let most = schema
            .get("maxItems")
            .and_then(Value::as_u64)
            .map_or(usize::MAX, |most| most as usize);
        let length = if depth > DEPTH {
            least
        } else {
            (least + self.choices.next() % 3).min(most)
        };
        match schema.get("items") {
            Some(Value::Array(items)) => Value::Array(
                items
                    .iter()
                    .map(|item| self.value(item, depth + 1))
                    .collect(),
            ),
            Some(item) => {
                let mut items: Vec<Value> = Vec::new();
                for _ in 0..length {
                    let next = self.value(item, depth + 1);
                    // A set holds each member once.
                    if !unique || !items.contains(&next) {
                        items.push(next);
                    }
                }
                Value::Array(items)
            }
            None => Value::Array(Vec::new()),
        }
    }

    fn object(&mut self, schema: &Map<String, Value>, depth: usize) -> Value {
        let required: Vec<&str> = schema
            .get("required")
            .and_then(Value::as_array)
            .map(|names| names.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let mut out = Map::new();
        if let Some(properties) = schema.get("properties").and_then(Value::as_object) {
            for (name, property) in properties {
                let must = required.contains(&name.as_str());
                // An optional field is taken on half the draws, and not at all
                // once the sample is deep, so a recursive type ends.
                let wanted = must || (depth <= DEPTH + 2 && self.choices.next().is_multiple_of(2));
                if wanted {
                    out.insert(name.clone(), self.value(property, depth + 1));
                }
            }
        }
        if let Some(extra @ Value::Object(_)) = schema.get("additionalProperties") {
            for index in 0..self.choices.next() % 3 {
                out.insert(format!("key{index}"), self.value(extra, depth + 1));
            }
        }
        Value::Object(out)
    }
}

/// One instance of `schema`, steered by `choices`.
pub fn sample(schema: &Value, choices: Choices) -> Value {
    Sampler {
        root: schema,
        choices,
    }
    .value(schema, 0)
}

/// `T`'s own published schema.
pub fn schema_of<T: JsonSchema>() -> Value {
    generated_schema::<T>()
}

/// A value sampled from `T`'s schema, which accepts it.
fn valid_sample<T: JsonSchema>(choices: Choices) -> Value {
    let name = std::any::type_name::<T>();
    let schema = schema_of::<T>();
    let value = sample(&schema, choices);
    let compiled = CompiledSchema::new(&schema).expect("a schema that compiles");
    compiled.validate(&value).unwrap_or_else(|error| {
        panic!("{name}: the sampler broke its own schema: {error:?}\n{value}")
    });
    value
}

/// A value the schema accepts, parsed as `T`: the schema and the type agree
/// about what a request or status may hold.
fn accepts<T: DeserializeOwned + JsonSchema>(choices: Choices) -> T {
    let name = std::any::type_name::<T>();
    let value = valid_sample::<T>(choices);
    serde_json::from_value(value.clone()).unwrap_or_else(|error| {
        panic!("{name}: its schema accepts what it cannot read: {error}\n{value}")
    })
}

/// The check for a type serde only reads.
pub fn read_only<T: DeserializeOwned + JsonSchema>(choices: Choices) {
    let _ = accepts::<T>(choices);
}

/// The check for a type serde only writes: its schema compiles and is
/// satisfiable.
pub fn schema_only<T: JsonSchema>(choices: Choices) {
    let _ = valid_sample::<T>(choices);
}

/// [`accepts`], then through serde and back: the value written is one the
/// type's schema accepts, and writing what was read back changes nothing.
pub fn round_trip<T: Serialize + DeserializeOwned + JsonSchema>(choices: Choices) {
    let name = std::any::type_name::<T>();
    let parsed: T = accepts(choices);
    let written = serde_json::to_value(&parsed).expect("a value serde writes");
    let schema = schema_of::<T>();
    let compiled = CompiledSchema::new(&schema).expect("a schema that compiles");
    compiled.validate(&written).unwrap_or_else(|error| {
        panic!("{name}: it writes what its schema refuses: {error:?}\n{written}")
    });
    let again: T = serde_json::from_value(written.clone())
        .unwrap_or_else(|error| panic!("{name}: it cannot read what it wrote: {error}\n{written}"));
    let rewritten = serde_json::to_value(&again).expect("a value serde writes");
    assert_eq!(written, rewritten, "{name}: a round trip changed the value");
}

/// Whichever variants, optional fields and sizes the bytes pick.
pub fn choices() -> impl Strategy<Value = Vec<u8>> {
    prop::collection::vec(any::<u8>(), 0..400)
}

/// Random samples each type is checked with, besides the smallest.
pub const CASES: u32 = 64;

/// Every check, on one type a `define_capability!` block declares.
pub fn declared<T: Serialize + DeserializeOwned + JsonSchema>() {
    round_trip::<T>(Choices::default());
    let config = ProptestConfig {
        failure_persistence: None,
        ..ProptestConfig::with_cases(CASES)
    };
    proptest!(config, |(bytes in choices())| round_trip::<T>(Choices::new(bytes)));
    gained_variant(std::any::type_name::<T>(), &schema_of::<T>());
}

const NEW_VARIANT: &str = "variant_added_later";

/// Add `NEW_VARIANT` to the first string `enum` a schema declares for a
/// plain property or definition, outside any `oneOf`, `anyOf` or `allOf`.
/// `false` when it declares none.
fn grow(schema: &mut Value) -> bool {
    let Value::Object(object) = schema else {
        return false;
    };
    let string = object.get("type") == Some(&Value::String("string".into()));
    if let (true, Some(Value::Array(variants))) = (string, object.get_mut("enum")) {
        variants.push(Value::String(NEW_VARIANT.into()));
        return true;
    }
    for key in ["$defs", "properties"] {
        if let Some(Value::Object(children)) = object.get_mut(key) {
            for child in children.values_mut() {
                if grow(child) {
                    return true;
                }
            }
        }
    }
    for key in ["items", "additionalProperties"] {
        if let Some(child) = object.get_mut(key)
            && grow(child)
        {
            return true;
        }
    }
    false
}

/// `before` grown by one string variant stays a valid schema; a request that
/// gained it is additive and a result that gained it is breaking. `false` when
/// the schema declares no plain string enum to grow.
pub fn gained_variant(name: &str, before: &Value) -> bool {
    let mut after = before.clone();
    if !grow(&mut after) {
        return false;
    }
    validate_schema(&after).unwrap_or_else(|error| panic!("{name}: {error:?}"));
    assert_eq!(
        compare_schemas(SchemaDirection::Input, before, &after),
        Compatibility::Additive,
        "{name}: a request that gained a variant must stay additive",
    );
    assert!(
        compare_schemas(SchemaDirection::Output, before, &after).is_breaking(),
        "{name}: a result that gained a variant must stay breaking",
    );
    assert!(
        compare_schemas(SchemaDirection::Input, &after, before).is_breaking(),
        "{name}: a request that lost a variant must stay breaking",
    );
    true
}
