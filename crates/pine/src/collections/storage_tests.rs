use super::*;
use crate::collections::{Element, Op, execute};
use crate::version::Version;
#[test]
fn collection_snapshot_shares_until_execution_write() {
    use std::rc::Rc;
    let mut state = crate::eval::ScriptState::new(1);
    let root = execute(
        state.arena.make_mut(),
        Version::V6,
        Op::From,
        &[Value::Num(1.0)],
    )
    .unwrap();
    state.arena.make_mut().set(GLOBALS, 0, root.clone());
    let snapshot = state.snapshot();
    let super::super::Image::Shared(committed) = state.arena.clone() else {
        panic!("shared collection image");
    };
    assert_eq!(Rc::strong_count(&committed), 3);
    execute(
        state.arena.make_mut(),
        Version::V6,
        Op::Push,
        &[root.clone(), Value::Num(2.0)],
    )
    .unwrap();
    let super::super::Image::Shared(current) = &state.arena else {
        panic!("shared collection image");
    };
    assert!(!Rc::ptr_eq(&committed, current));
    let Value::Collection(_, handle) = root else {
        panic!("array handle");
    };
    assert_eq!(committed.len(handle as usize), 1);
    assert_eq!(state.arena.len(handle as usize), 2);
    state.restore(snapshot, &[VarMode::Var]);
    assert_eq!(state.arena.len(handle as usize), 1);
}
#[test]
fn first_varip_allocation_promotes_next_snapshot() {
    use super::super::Image;
    let mut state = crate::eval::ScriptState::new(1);
    let snapshot = state.snapshot();
    assert!(matches!(state.arena, Image::Owned(_)));
    let root = execute(
        state.arena.make_mut(),
        Version::V6,
        Op::From,
        &[Value::Num(1.0)],
    )
    .unwrap();
    state.arena.make_mut().set(GLOBALS, 0, root);
    state.restore(snapshot, &[VarMode::Varip]);
    assert!(matches!(state.arena, Image::Owned(_)));
    let snapshot = state.snapshot();
    assert!(matches!(state.arena, Image::Shared(_)));
    let root = state.arena.get(GLOBALS, 0);
    execute(
        state.arena.make_mut(),
        Version::V6,
        Op::Push,
        &[root, Value::Num(2.0)],
    )
    .unwrap();
    state.restore(snapshot, &[VarMode::Varip]);
    let root = state.arena.get(GLOBALS, 0);
    assert_eq!(
        execute(
            state.arena.make_mut(),
            Version::V6,
            Op::Size(false),
            &[root]
        )
        .unwrap(),
        Value::Num(2.0)
    );
    state.arena.make_mut().set(GLOBALS, 0, Value::Na);
    collect(state.arena.make_mut());
    assert_eq!(state.arena.words[COLLECTIONS], 0);
}
#[test]
fn collection_image_growth_reclamation_and_cow() {
    let mut arena = Arena::default();
    arena.resize(GLOBALS, 1);
    let root = execute(&mut arena, Version::V5, Op::NewArray(Element::Float), &[]).unwrap();
    arena.set(GLOBALS, 0, root.clone());
    let snapshot = arena.clone();
    for i in 0..1000 {
        execute(
            &mut arena,
            Version::V5,
            Op::Push,
            &[root.clone(), Value::Num(f64::from(i))],
        )
        .unwrap();
    }
    assert_eq!(
        execute(
            &mut snapshot.clone(),
            Version::V5,
            Op::Size(false),
            std::slice::from_ref(&root)
        )
        .unwrap(),
        Value::Num(0.0)
    );
    assert_eq!(
        execute(
            &mut arena,
            Version::V5,
            Op::Size(false),
            std::slice::from_ref(&root)
        )
        .unwrap(),
        Value::Num(1000.0)
    );
    for _ in 0..100 {
        execute(&mut arena, Version::V5, Op::From, &[Value::Num(5.0)]).unwrap();
        collect(&mut arena);
    }
    let size = arena.words.len();
    for _ in 0..1000 {
        execute(&mut arena, Version::V5, Op::From, &[Value::Num(5.0)]).unwrap();
        collect(&mut arena);
    }
    assert_eq!(arena.words.len(), size);
}
