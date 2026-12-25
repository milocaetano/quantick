//! The drawings a script makes with `draw.line`, `draw.box`, `draw.text` and
//! `draw.circle`, applied in bar order to its [`ObjectStore`].
//!
//! Each kind docks as one file under `script_drawings/` and one line in
//! [`KINDS`]: its name, the fields its spec takes, and the [`Shape`] it
//! builds from them. The prelude checks a call against the same fields, so
//! a wrong spec stops the script on its own line, and this side checks
//! again before anything is kept.
//!
//! A call that a limit refuses returns `false` and is counted, never
//! dropped quietly.

use serde_json::{Map, Value, json};

use crate::objects::{
    Anchor, Area, Drawing, Keep, MAX_DRAW_CALLS_PER_BAR, MAX_DRAWINGS_PER_KIND, MAX_KEY_CHARS,
    MAX_TEXT_CHARS, ObjectStore, Shape,
};
use crate::output::Rgba8;

mod boxes;
mod circles;
mod lines;
mod texts;

/// One field of a kind's spec, and its default when it is optional.
pub(crate) enum Field {
    /// `{ time, price }` or `{ barsAgo, price }`; required.
    Point,
    /// `"#RRGGBB"` or `"#RRGGBBAA"`.
    Color(&'static str),
    /// A number from `min` to `max`.
    Number {
        min: f64,
        max: f64,
        default: f64,
    },
    Bool(bool),
    /// A string of at most [`MAX_TEXT_CHARS`]; required. Longer is refused.
    Text,
    /// One of the names, the first by default.
    Choice(&'static [&'static str]),
}

/// One kind of drawing a script may make.
pub(crate) struct Kind {
    /// The `draw.*` call.
    pub name: &'static str,
    pub fields: &'static [(&'static str, Field)],
    /// The shape of a spec that passed its fields' checks.
    pub shape: fn(&Spec<'_>) -> Option<Shape>,
}

/// Every kind a script may draw.
pub(crate) const KINDS: [&Kind; 4] = [&lines::KIND, &boxes::KIND, &texts::KIND, &circles::KIND];

fn kind(name: &str) -> Option<&'static Kind> {
    KINDS.into_iter().find(|kind| kind.name == name)
}

/// The kinds, their fields and the limits, as the prelude reads them on load.
pub(crate) fn catalogue() -> Value {
    let field = |field: &Field| match field {
        Field::Point => json!({ "type": "point" }),
        Field::Color(default) => json!({ "type": "color", "default": default }),
        Field::Number { min, max, default } => {
            json!({ "type": "number", "min": min, "max": max, "default": default })
        }
        Field::Bool(default) => json!({ "type": "bool", "default": default }),
        Field::Text => json!({ "type": "text" }),
        Field::Choice(names) => json!({ "type": "choice", "options": names, "default": names[0] }),
    };
    let kinds: Map<String, Value> = (KINDS.into_iter())
        .map(|kind| {
            let fields: Map<String, Value> = (kind.fields.iter())
                .map(|(name, spec)| ((*name).to_owned(), field(spec)))
                .collect();
            (kind.name.to_owned(), Value::Object(fields))
        })
        .collect();
    json!({
        "kinds": kinds,
        "limits": {
            "calls": MAX_DRAW_CALLS_PER_BAR,
            "kept": MAX_DRAWINGS_PER_KIND,
            "text": MAX_TEXT_CHARS,
            "key": MAX_KEY_CHARS,
        },
    })
}

/// What the prelude needs again after a fresh load: every kept key with its
/// kind, oldest first, and the refused and replaced counts.
pub(crate) fn mirror(store: &ObjectStore) -> Value {
    let keys: Vec<Value> = (store.drawings())
        .map(|drawing| json!([drawing.key, drawing.kind]))
        .collect();
    let status = store.status();
    json!({ "keys": keys, "refused": status.refused, "replaced": status.replaced })
}

/// Apply one bar's drawing calls, `[calls, refused]` as the prelude wrote
/// them, to `store`, the committed set or a preview's layer over it; `bar`
/// is the index of the bar they were made on.
/// A call this side cannot read is refused and counted.
pub(crate) fn apply(store: &mut impl Keep, drawn: &Value, bar: i64) {
    let Some([calls, refused]) = drawn.as_array().map(Vec::as_slice) else {
        store.refuse(1);
        return;
    };
    store.refuse(refused.as_u64().unwrap_or(1));
    let calls = calls.as_array().map_or(&[][..], Vec::as_slice);
    let (kept, over) = calls.split_at(calls.len().min(MAX_DRAW_CALLS_PER_BAR));
    store.refuse(u64::try_from(over.len()).unwrap_or(u64::MAX));
    for call in kept {
        if !apply_call(store, call, bar) {
            store.refuse(1);
        }
    }
}

/// `false` when the call is not one this side reads.
fn apply_call(store: &mut impl Keep, call: &Value, bar: i64) -> bool {
    let Some(call) = call.as_array() else {
        return false;
    };
    match call.as_slice() {
        [name] if name == "clear" => store.clear(),
        [name, key] if name == "remove" => match key.as_str() {
            Some(key) => store.remove(key),
            None => return false,
        },
        [name, key, area, values] => {
            let drawing = (|| {
                let kind = kind(name.as_str()?)?;
                let key = key.as_str().filter(|key| valid_key(key))?;
                let area = Area::parse(area.as_str()?)?;
                let spec = Spec {
                    values: values.as_object()?,
                    bar,
                };
                let checked = kind
                    .fields
                    .iter()
                    .all(|(name, field)| spec.holds(name, field));
                let shape = (kind.shape)(&spec).filter(|_| checked)?;
                Some(Drawing {
                    key: key.to_owned(),
                    kind: kind.name,
                    area,
                    shape,
                })
            })();
            let Some(drawing) = drawing else {
                return false;
            };
            // A full kind counts its own refusal.
            store.put(drawing);
        }
        _ => return false,
    }
    true
}

fn valid_key(key: &str) -> bool {
    !key.is_empty() && key.chars().count() <= MAX_KEY_CHARS
}

/// One call's spec as the prelude checked it: points as
/// `[barsAgo, time, price]`, colours as `"#RRGGBBAA"`.
pub(crate) struct Spec<'a> {
    values: &'a Map<String, Value>,
    /// The bar the call was made on.
    bar: i64,
}

impl Spec<'_> {
    pub(crate) fn point(&self, name: &str) -> Option<Anchor> {
        let [back, time, price] = self.values.get(name)?.as_array()?.as_slice() else {
            return None;
        };
        let back = back.as_i64().filter(|back| *back >= 0)?;
        let price = price.as_f64().filter(|price| price.is_finite())?;
        Some(Anchor {
            bar: self.bar.checked_sub(back)?,
            time: time.as_i64()?,
            price,
        })
    }

    pub(crate) fn color(&self, name: &str) -> Option<Rgba8> {
        crate::javascript::hex_color(self.values.get(name)?.as_str()?)
    }

    pub(crate) fn number(&self, name: &str) -> Option<f64> {
        self.values.get(name)?.as_f64()
    }

    pub(crate) fn flag(&self, name: &str) -> Option<bool> {
        self.values.get(name)?.as_bool()
    }

    pub(crate) fn text(&self, name: &str) -> Option<&str> {
        self.values.get(name)?.as_str()
    }

    /// Whether field `name` holds what `field` allows.
    fn holds(&self, name: &str, field: &Field) -> bool {
        match field {
            Field::Point => self.point(name).is_some(),
            Field::Color(_) => self.color(name).is_some(),
            Field::Number { min, max, .. } => self
                .number(name)
                .is_some_and(|n| (*min..=*max).contains(&n)),
            Field::Bool(_) => self.flag(name).is_some(),
            Field::Text => self
                .text(name)
                .is_some_and(|text| text.chars().count() <= MAX_TEXT_CHARS),
            Field::Choice(names) => self.text(name).is_some_and(|text| names.contains(&text)),
        }
    }
}

#[cfg(test)]
#[path = "script_drawings/tests.rs"]
mod tests;
