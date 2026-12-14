use super::*;

fn line(x: i64) -> LineObj {
    LineObj {
        x1: x,
        y1: 1.0,
        x2: x + 1,
        y2: 2.0,
        color: Rgba8::opaque(255, 255, 255),
        width: 1.0,
    }
}

#[test]
fn create_mutate_delete_round_trip() {
    let mut store = ObjectStore::new();
    let id = store.new_line(line(0));
    store.line_mut(id).expect("exists").x2 = 42;
    assert_eq!(store.snapshot().lines[0].x2, 42);
    store.delete_line(id);
    assert!(store.snapshot().lines.is_empty());
    assert!(store.line_mut(id).is_none(), "stale ids miss, never panic");
}

#[test]
fn the_cap_collects_the_oldest() {
    let mut store = ObjectStore::new();
    for i in 0..(MAX_OBJECTS_PER_KIND as i64 + 3) {
        store.new_line(line(i));
    }
    let snapshot = store.snapshot();
    assert_eq!(snapshot.lines.len(), MAX_OBJECTS_PER_KIND);
    assert_eq!(snapshot.lines[0].x1, 3, "the three oldest were collected");
}

#[test]
fn every_mutation_bumps_the_revision() {
    let mut store = ObjectStore::new();
    let r0 = store.revision();
    let id = store.new_label(LabelObj {
        x: 0,
        y: 1.0,
        text: "HH".to_owned(),
        color: Rgba8::opaque(0, 0, 0),
        text_color: Rgba8::opaque(255, 255, 255),
        style: LabelStyle::Down,
    });
    let r1 = store.revision();
    assert!(r1 > r0);
    store.label_mut(id);
    assert!(store.revision() > r1);
}

#[test]
fn clones_are_bounded_by_the_caps() {
    let mut store = ObjectStore::new();
    for i in 0..2_000 {
        store.new_line(line(i));
    }
    let clone = store.clone();
    assert_eq!(clone.counts().0, MAX_OBJECTS_PER_KIND);
}
