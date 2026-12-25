#![allow(clippy::unwrap_used)]

use serde_json::{Value, json};

use super::{apply, catalogue, mirror};
use crate::objects::{
    Anchor, AtLimit, MAX_DRAW_CALLS_PER_BAR, MAX_TEXT_CHARS, ObjectStore, Shape, TextAnchor,
    TextSize,
};

/// Three bars of calls as the prelude writes them: a box and a text on bar
/// 10, the text moved and a circle on bar 11, the box removed on bar 12.
fn bars() -> [(i64, Value); 3] {
    [
        (
            10,
            json!([[
                ["box", "zone", "trail", {
                    "from": [2, 8_000, 101.5], "to": [0, 10_000, 100.0],
                    "border": "#112233FF", "fill": "#11223344",
                }],
                ["text", "note", "both", {
                    "at": [0, 10_000, 102.0], "text": "absorbed 12",
                    "color": "#FFFFFFFF", "size": "small", "anchor": "above",
                }],
            ], 0]),
        ),
        (
            11,
            json!([[
                ["text", "note", "both", {
                    "at": [1, 10_000, 103.0], "text": "absorbed 14",
                    "color": "#FFFFFFFF", "size": "small", "anchor": "above",
                }],
                ["circle", "dot", "tape", {
                    "at": [0, 11_250, 99.0], "radius": 6, "color": "#2ECC71FF", "filled": false,
                }],
            ], 0]),
        ),
        (12, json!([[["remove", "zone"]], 0])),
    ]
}

fn run(bars: &[(i64, Value)]) -> ObjectStore {
    let mut store = ObjectStore::new(AtLimit::Refuse);
    for (bar, drawn) in bars {
        apply(&mut store, drawn, *bar);
    }
    store
}

#[test]
fn the_same_calls_give_the_same_drawing_list() {
    let first = run(&bars());
    assert_eq!(first.snapshot(), run(&bars()).snapshot());
    let golden: Vec<(&str, &str, Shape)> = vec![
        (
            "note",
            "text",
            Shape::Text {
                at: Anchor {
                    bar: 10,
                    time: 10_000,
                    price: 103.0,
                },
                text: "absorbed 14".to_owned(),
                color: crate::Rgba8::opaque(255, 255, 255),
                size: TextSize::Small,
                anchor: TextAnchor::Above,
            },
        ),
        (
            "dot",
            "circle",
            Shape::Circle {
                at: Anchor {
                    bar: 11,
                    time: 11_250,
                    price: 99.0,
                },
                radius: 6.0,
                color: crate::Rgba8::opaque(0x2E, 0xCC, 0x71),
                filled: false,
            },
        ),
    ];
    let got: Vec<(&str, &str, Shape)> = (first.drawings())
        .map(|drawing| (drawing.key.as_str(), drawing.kind, drawing.shape.clone()))
        .collect();
    assert_eq!(got, golden);
    assert_eq!(first.status().refused, 0);
}

#[test]
fn a_box_reads_its_corners_back_from_the_bar_it_was_drawn_on() {
    let store = run(&bars()[..1]);
    let Some(Shape::Box { from, to, .. }) = store.drawings().next().map(|d| &d.shape) else {
        panic!("the first drawing is the box");
    };
    assert_eq!((from.bar, from.time, from.price), (8, 8_000, 101.5));
    assert_eq!((to.bar, to.price), (10, 100.0));
}

#[test]
fn every_refusal_is_counted() {
    let mut store = ObjectStore::new(AtLimit::Refuse);
    let circle = |key: String| {
        json!(["circle", key, "trail", {
            "at": [0, 0, 1.0], "radius": 4, "color": "#FFFFFFFF", "filled": true,
        }])
    };
    let many: Vec<Value> = (0..MAX_DRAW_CALLS_PER_BAR + 3)
        .map(|n| circle(format!("c{n}")))
        .collect();
    apply(&mut store, &json!([many, 2]), 0);
    assert_eq!(store.status().kept, MAX_DRAW_CALLS_PER_BAR);
    assert_eq!(
        store.status().refused,
        5,
        "two the prelude refused, three past the calls"
    );
    let long = "x".repeat(MAX_TEXT_CHARS + 1);
    let bad = json!([[
        ["text", "long", "trail", { "at": [0, 0, 1.0], "text": long, "color": "#FFFFFFFF",
            "size": "normal", "anchor": "center" }],
        ["circle", "unknown area", "chart", { "at": [0, 0, 1.0], "radius": 4,
            "color": "#FFFFFFFF", "filled": true }],
        ["circle", "too big", "trail", { "at": [0, 0, 1.0], "radius": 500,
            "color": "#FFFFFFFF", "filled": true }],
        ["arrow", "unknown kind", "trail", {}],
        "not a call",
    ], 0]);
    apply(&mut store, &bad, 1);
    assert_eq!(store.status().refused, 10);
    assert_eq!(
        store.status().kept,
        MAX_DRAW_CALLS_PER_BAR,
        "none of them was kept"
    );
}

#[test]
fn a_fresh_load_gets_every_key_back_in_order() {
    let store = run(&bars());
    assert_eq!(
        mirror(&store),
        json!({ "keys": [["note", "text"], ["dot", "circle"]], "refused": 0, "replaced": 0 })
    );
}

#[test]
fn the_prelude_learns_every_kind_and_limit() {
    let catalogue = catalogue();
    let kinds: Vec<&String> = catalogue["kinds"].as_object().unwrap().keys().collect();
    assert_eq!(kinds, ["box", "circle", "line", "text"]);
    assert_eq!(catalogue["limits"]["kept"], 500);
    assert_eq!(catalogue["kinds"]["text"]["size"]["default"], "normal");
}
