use super::*;

#[test]
fn fixed_offsets_survive_growth_and_word_copy_restore() {
    let mut arena = Arena::default();
    arena.resize(GLOBALS, 2);
    arena.resize(REGISTERS, 4);
    let global = arena.offset(GLOBALS);
    let register = arena.offset(REGISTERS) + 2;
    arena.set_at(global, Value::Num(42.0));
    arena.copy_at(global, register);
    let committed = arena.words.clone();
    arena.resize(LOCALS, 4096);
    arena.set(LOCALS, 4095, Value::Str(Rc::new("payload".repeat(4096))));
    assert_eq!(arena.get_at(register), Value::Num(42.0));
    arena.set_at(global, Value::Num(99.0));
    arena.words = committed;
    assert_eq!(arena.get_at(global), Value::Num(42.0));
    assert_eq!(arena.number_at(register), Some(42.0));
}

#[test]
fn copied_words_own_nested_values_and_bounded_history() {
    let mut arena = Arena::default();
    arena.resize(GLOBALS, 2);
    let nested = Value::Tuple(Rc::new(vec![
        Value::Str(Rc::new("arena text".into())),
        Value::Bool(true),
    ]));
    arena.set(GLOBALS, 0, nested.clone());
    arena.history((0, 0), 0, nested.clone(), 3, true);
    arena.commit_histories();
    let mut restored = Arena {
        words: arena.words.clone(),
    };
    arena.set(GLOBALS, 0, Value::Na);
    assert_eq!(restored.get(GLOBALS, 0), nested);
    assert_eq!(restored.history((0, 0), 1, Value::Na, 3, false), nested);
    for i in 0..20 {
        restored.history((0, 0), 0, Value::Num(f64::from(i)), 3, true);
        restored.commit_histories();
    }
    let words = restored.words.len();
    for i in 20..200 {
        restored.history((0, 0), 0, Value::Num(f64::from(i)), 3, true);
        restored.commit_histories();
    }
    assert_eq!(restored.words.len(), words);
    assert_eq!(
        restored.history((0, 0), 3, Value::Na, 3, false),
        Value::Num(197.0)
    );
    assert_eq!(restored.history((0, 0), 4, Value::Na, 3, false), Value::Na);
}

#[test]
fn overwritten_text_and_temporary_frames_reuse_storage() {
    let mut arena = Arena::default();
    arena.resize(GLOBALS, 1);
    for _ in 0..2 {
        for length in [2, 17, 9, 33] {
            arena.set(GLOBALS, 0, Value::Str(Rc::new("x".repeat(length))));
            arena.resize(LOCALS, 12);
            arena.set(LOCALS, 11, Value::Str(Rc::new("local".into())));
            arena.resize(LOCALS, 0);
        }
    }
    let words = arena.words.len();
    for _ in 0..100 {
        for length in [2, 17, 9, 33] {
            arena.set(GLOBALS, 0, Value::Str(Rc::new("x".repeat(length))));
            arena.resize(LOCALS, 12);
            assert_eq!(arena.get(LOCALS, 11), Value::Na);
            arena.set(LOCALS, 11, Value::Str(Rc::new("local".into())));
            arena.resize(LOCALS, 0);
        }
    }
    assert_eq!(arena.words.len(), words);
}

#[test]
fn skipped_history_does_not_create_committed_samples() {
    let mut arena = Arena::default();
    assert_eq!(
        arena.history((1, 0), 1, Value::Bool(true), 3, false),
        Value::NaBool
    );
    arena.commit_histories();
    assert_eq!(
        arena.history((1, 0), 1, Value::Bool(true), 3, true),
        Value::NaBool
    );
}
