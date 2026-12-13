use super::*;
#[test]
fn registered_models_update_deterministically() {
    fn run<M: Model<State = i64, Intent = (i64, u64), Effects = (i64, u64)>>()
    -> (i64, Vec<(i64, u64)>) {
        let mut state = 0;
        let effects = [(3, 10), (-1, 20), (7, 20)]
            .into_iter()
            .map(|intent| M::update(&mut state, intent))
            .collect();
        (state, effects)
    }
    assert_eq!(run::<first::Model>(), (9, vec![(3, 10), (2, 20), (9, 20)]));
    assert_eq!(
        run::<second::Model>(),
        (18, vec![(6, 10), (4, 20), (18, 20)])
    );
    assert_eq!(run::<first::Model>(), run::<first::Model>());
    assert_eq!(run::<second::Model>(), run::<second::Model>());
}
