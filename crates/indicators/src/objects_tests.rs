use super::*;

fn circle(key: &str, bar: i64) -> Drawing {
    Drawing {
        key: key.to_owned(),
        kind: "circle",
        area: Area::Trail,
        shape: Shape::Circle {
            at: Anchor {
                bar,
                time: bar * 1_000,
                price: 100.0,
            },
            radius: 4.0,
            color: Rgba8::opaque(255, 255, 255),
            filled: true,
        },
    }
}

fn keys(store: &ObjectStore) -> Vec<&str> {
    store
        .drawings()
        .map(|drawing| drawing.key.as_str())
        .collect()
}

#[test]
fn a_key_updates_in_place_and_keeps_its_first_place() {
    let mut store = ObjectStore::new(AtLimit::Refuse);
    assert!(store.put(circle("a", 0)));
    assert!(store.put(circle("b", 1)));
    assert!(store.put(circle("a", 2)));
    assert_eq!(keys(&store), ["a", "b"]);
    let Some(Shape::Circle { at, .. }) = store.drawings().next().map(|d| &d.shape) else {
        panic!("a circle");
    };
    assert_eq!(at.bar, 2, "the update took");
    store.remove("a");
    store.remove("missing");
    assert_eq!(keys(&store), ["b"]);
}

#[test]
fn drawing_the_same_thing_again_publishes_nothing() {
    let mut store = ObjectStore::new(AtLimit::Refuse);
    store.put(circle("a", 0));
    let revision = store.revision();
    store.put(circle("a", 0));
    assert_eq!(store.revision(), revision);
}

#[test]
fn past_the_limit_a_new_key_is_refused_and_counted() {
    let mut store = ObjectStore::new(AtLimit::Refuse);
    for bar in 0..MAX_DRAWINGS_PER_KIND as i64 {
        assert!(store.put(circle(&format!("c{bar}"), bar)));
    }
    assert!(!store.put(circle("late", 0)), "a new key is refused");
    assert!(store.put(circle("c0", 9)), "an existing key still updates");
    let mut line = circle("other kind", 0);
    line.kind = "line";
    assert!(store.put(line), "the limit is per kind");
    assert_eq!(
        store.status(),
        DrawStatus {
            kept: MAX_DRAWINGS_PER_KIND + 1,
            limit: MAX_DRAWINGS_PER_KIND,
            refused: 1,
            replaced: 0,
        }
    );
    assert_eq!(keys(&store)[0], "c0", "nothing was dropped");
}

#[test]
fn replace_oldest_drops_the_oldest_of_the_kind_and_counts_it_apart() {
    let mut store = ObjectStore::new(AtLimit::ReplaceOldest);
    for bar in 0..MAX_DRAWINGS_PER_KIND as i64 {
        store.put(circle(&format!("c{bar}"), bar));
    }
    assert!(store.put(circle("late", 0)));
    assert_eq!(keys(&store)[0], "c1");
    assert_eq!(keys(&store).last(), Some(&"late"));
    assert_eq!(store.status().refused, 0, "nothing was refused");
    assert_eq!(store.status().replaced, 1);
    assert_eq!(store.status().kept, MAX_DRAWINGS_PER_KIND);
}

#[test]
fn clear_keeps_the_counts_and_reset_forgets_them() {
    let mut store = ObjectStore::new(AtLimit::Refuse);
    store.put(circle("a", 0));
    store.refuse(2);
    store.count_replaced();
    store.clear();
    assert!(keys(&store).is_empty());
    assert_eq!((store.status().refused, store.status().replaced), (2, 1));
    store.reset();
    assert!(keys(&store).is_empty());
    assert_eq!((store.status().refused, store.status().replaced), (0, 0));
}

/// A full store of circles `c0..` under `at_limit`, one refusal already
/// counted, and a line.
fn full(at_limit: AtLimit) -> ObjectStore {
    let mut store = ObjectStore::new(at_limit);
    for bar in 0..MAX_DRAWINGS_PER_KIND as i64 {
        store.put(circle(&format!("c{bar}"), bar));
    }
    let mut line = circle("line", 0);
    line.kind = "line";
    store.put(line);
    store.refuse(1);
    store
}

/// One preview's calls, each a case the layer must get right.
fn cases() -> Vec<(&'static str, Vec<Op>)> {
    use Op::{Clear, Line, Put, Refuse, Remove};
    vec![
        ("nothing", vec![]),
        ("an update in place", vec![Put("c3", 99)]),
        ("a new key past the limit", vec![Put("late", 1)]),
        (
            "two new keys past the limit",
            vec![Put("late", 1), Put("later", 2)],
        ),
        (
            "a committed key removed and drawn again",
            vec![Remove("c0"), Put("c0", 7)],
        ),
        (
            "an updated key removed",
            vec![Put("c5", 9), Remove("c5"), Remove("missing")],
        ),
        (
            "a new key removed",
            vec![Remove("c1"), Put("new", 3), Remove("new")],
        ),
        ("a kind changed in place", vec![Line("c2")]),
        (
            "a clear, then a committed key drawn again",
            vec![
                Put("late", 1),
                Clear,
                Put("c4", 4),
                Put("fresh", 5),
                Refuse(3),
            ],
        ),
    ]
}

#[derive(Clone, Copy)]
enum Op {
    Put(&'static str, i64),
    Line(&'static str),
    Remove(&'static str),
    Clear,
    Refuse(u64),
}

fn run(store: &mut impl Keep, op: Op) {
    match op {
        Op::Put(key, bar) => {
            store.put(circle(key, bar));
        }
        Op::Line(key) => {
            let mut line = circle(key, 0);
            line.kind = "line";
            store.put(line);
        }
        Op::Remove(key) => store.remove(key),
        Op::Clear => store.clear(),
        Op::Refuse(calls) => store.refuse(calls),
    }
}

#[test]
fn a_preview_layer_paints_what_a_copy_of_the_store_would() {
    for at_limit in [AtLimit::Refuse, AtLimit::ReplaceOldest] {
        let committed = full(at_limit);
        for (name, ops) in cases() {
            let before = committed.snapshot();
            let revision = committed.revision();
            let mut copy = committed.clone();
            let mut preview = committed.preview();
            for &op in &ops {
                run(&mut copy, op);
                run(&mut preview, op);
            }
            let layered = preview.snapshot();
            let copied = copy.snapshot();
            assert_eq!(layered.status, copied.status, "{at_limit:?} {name}");
            assert!(
                layered.drawings().eq(copied.drawings()),
                "{at_limit:?} {name}: the same drawings, in the same order"
            );
            assert_eq!(
                committed.snapshot(),
                before,
                "{at_limit:?} {name}: untouched"
            );
            assert_eq!(committed.revision(), revision, "{at_limit:?} {name}");
        }
    }
}

#[test]
fn a_preview_shares_the_committed_drawings_and_copies_none() {
    let committed = full(AtLimit::ReplaceOldest);
    let mut preview = committed.preview();
    preview.put(circle("late", 1));
    let layered = preview.snapshot();
    assert!(Arc::ptr_eq(&layered.committed, &committed.drawings));
    assert_eq!(layered.layer.put.len(), 1, "the layer holds the one change");
    assert_eq!(
        layered.layer.removed.len(),
        1,
        "and the one drawing it replaced"
    );
    assert_eq!(
        (layered.status.refused, layered.status.replaced),
        (1, 1),
        "the counts stay apart"
    );
}
