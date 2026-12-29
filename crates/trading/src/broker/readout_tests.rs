use super::Fact;

#[test]
fn only_unknown_is_both_possible_and_unsure() {
    for (fact, may_be, surely) in [
        (Fact::Yes, true, true),
        (Fact::No, false, false),
        (Fact::Unknown, true, false),
    ] {
        assert_eq!((fact.may_be(), fact.surely()), (may_be, surely), "{fact:?}");
    }
}
