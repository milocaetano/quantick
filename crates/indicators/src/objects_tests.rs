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
    let Shape::Circle { at, .. } = &store.snapshot().drawings[0].shape else {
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
        }
    );
    assert_eq!(keys(&store)[0], "c0", "nothing was dropped");
}

#[test]
fn replace_oldest_drops_the_oldest_of_the_kind_and_counts_it() {
    let mut store = ObjectStore::new(AtLimit::ReplaceOldest);
    for bar in 0..MAX_DRAWINGS_PER_KIND as i64 {
        store.put(circle(&format!("c{bar}"), bar));
    }
    assert!(store.put(circle("late", 0)));
    assert_eq!(keys(&store)[0], "c1");
    assert_eq!(keys(&store).last(), Some(&"late"));
    assert_eq!(store.status().refused, 1);
    assert_eq!(store.status().kept, MAX_DRAWINGS_PER_KIND);
}

#[test]
fn clear_keeps_the_count_and_reset_forgets_it() {
    let mut store = ObjectStore::new(AtLimit::Refuse);
    store.put(circle("a", 0));
    store.refuse(2);
    store.clear();
    assert!(keys(&store).is_empty());
    assert_eq!(store.status().refused, 2);
    store.reset();
    assert!(keys(&store).is_empty());
    assert_eq!(store.status().refused, 0);
}
