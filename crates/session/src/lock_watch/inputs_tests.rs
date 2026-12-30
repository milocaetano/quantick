use quantick_indicators::{InputDetails, InputSpec};

use super::*;

/// `Most` keyed `name`, up to `max`.
fn number(name: &str, title: &str, default: i64, max: i64) -> InputSpec {
    InputSpec::Int {
        name: name.to_owned(),
        title: title.to_owned(),
        default,
        min: None,
        max: Some(max),
        step: None,
        options: Vec::new(),
    }
}

fn flag(name: &str) -> InputSpec {
    InputSpec::Bool {
        name: name.to_owned(),
        title: name.to_owned(),
        default: false,
    }
}

/// A lock that declares `inputs`.
fn lock(inputs: Vec<InputSpec>) -> LockDeclaration {
    LockDeclaration {
        title: "A".to_owned(),
        details: vec![InputDetails::default(); inputs.len()],
        inputs,
        reads: Vec::new(),
        standing: false,
        summary: None,
    }
}

fn change(name: &str, value: Option<InputValue>) -> InputChange {
    InputChange {
        name: name.to_owned(),
        value,
    }
}

fn saved(inputs: &LockInputs, lock: &LockDeclaration) -> SavedLock {
    let mut saved = SavedLock {
        id: "a.js".to_owned(),
        script: "a.js".to_owned(),
        source: String::new(),
        names: Vec::new(),
        inputs: Vec::new(),
        unset: Vec::new(),
        counts: false,
        asset: None,
    };
    inputs.save(lock, &mut saved);
    saved
}

#[test]
fn an_edited_text_keeps_the_values_it_still_takes_and_says_the_rest() {
    let int = |value: i64| InputValue::Int(value);
    let old = lock(vec![number("most", "Most", 5, 100), flag("on")]);
    let mut inputs = LockInputs::defaults(&old);
    for change in [
        change("most", Some(int(50))),
        change("on", Some(InputValue::Bool(true))),
    ] {
        inputs.change(&old, &change).expect("it takes it");
    }
    let saved = saved(&inputs, &old);
    // What the new text declares, then the values and what is dropped.
    type Row = (LockDeclaration, Vec<InputValue>, Vec<&'static str>);
    let on = InputValue::Bool(true);
    let rows: [(&str, Row); 5] = [
        (
            "a new label and another order",
            (
                lock(vec![flag("on"), number("most", "Farthest", 7, 100)]),
                vec![on.clone(), int(50)],
                vec![],
            ),
        ),
        (
            "a lower limit",
            (
                lock(vec![number("most", "Most", 5, 45), flag("on")]),
                vec![int(5), on.clone()],
                vec!["most = 50: the input does not take it now"],
            ),
        ),
        (
            "another kind",
            (
                lock(vec![flag("most"), flag("on")]),
                vec![InputValue::Bool(false), on.clone()],
                vec!["most = 50: the input does not take it now"],
            ),
        ),
        (
            "another key",
            (
                lock(vec![number("far", "Far", 5, 100), flag("on")]),
                vec![int(5), on],
                vec!["most = 50: the text has no such input now"],
            ),
        ),
        (
            "nothing left",
            (
                lock(vec![]),
                vec![],
                vec![
                    "most = 50: the text has no such input now",
                    "on = true: the text has no such input now",
                ],
            ),
        ),
    ];
    for (name, (new, values, says)) in rows {
        let (kept, dropped) = LockInputs::bind(&saved, Some(&old), &new);
        assert_eq!(kept.values, values, "{name}");
        let told: Vec<_> = dropped.iter().map(ToString::to_string).collect();
        assert_eq!(told, says, "{name}");
    }
}

#[test]
fn a_value_never_changed_follows_the_default_and_a_first_key_keeps_the_rest() {
    let old = lock(vec![
        number("Most", "Most", 5, 100),
        number("Few", "Few", 1, 100),
    ]);
    let mut inputs = LockInputs::defaults(&old);
    inputs
        .change(&old, &change("Few", Some(InputValue::Int(2))))
        .expect("it takes it");
    let mut saved = saved(&inputs, &old);
    let new = lock(vec![
        number("most", "Most", 9, 100),
        number("few", "Few", 3, 100),
    ]);
    let kept = |saved: &SavedLock, was: Option<&LockDeclaration>| {
        let (kept, dropped) = LockInputs::bind(saved, was, &new);
        (kept.values, dropped.len())
    };
    let values = |values: [i64; 2]| values.map(InputValue::Int).to_vec();
    assert_eq!(kept(&saved, Some(&old)), (values([9, 2]), 0));
    assert_eq!(
        kept(&saved, None),
        (values([9, 2]), 0),
        "it no longer loads"
    );
    // From before names: the old text says them, else nothing does.
    saved.names.clear();
    saved.unset.clear();
    assert_eq!(kept(&saved, Some(&old)), (values([9, 2]), 0));
    assert_eq!(kept(&saved, None), (values([9, 3]), 2));

    // Two values for one input: the one under its key, wherever it stands.
    let both = [
        number("few", "Few now", 1, 100),
        number("Few", "Few", 1, 100),
    ];
    for inputs in [both.clone().to_vec(), both.into_iter().rev().collect()] {
        let old = lock(inputs);
        let mut inputs = LockInputs::defaults(&old);
        for (name, value) in [("few", 7), ("Few", 50)] {
            let change = change(name, Some(InputValue::Int(value)));
            inputs.change(&old, &change).expect("it takes it");
        }
        let saved = self::saved(&inputs, &old);
        assert_eq!(kept(&saved, Some(&old)), (values([9, 7]), 1));
    }
}

#[test]
fn a_value_that_was_set_stays_when_the_default_passes_through_it() {
    let text = |default| lock(vec![number("most", "Most", default, 100)]);
    let set = |value: Option<i64>| change("most", value.map(InputValue::Int));
    // What is set at a default of 40, and what holds once it was 50 and is 90.
    let rows = [
        (vec![], 90),
        (vec![set(Some(50))], 50),
        (vec![set(Some(40))], 40),
        (vec![set(Some(50)), set(None)], 90),
    ];
    for (changes, wants) in rows {
        let mut inputs = LockInputs::defaults(&text(40));
        for change in &changes {
            inputs.change(&text(40), change).expect("it takes it");
        }
        for [old, new] in [[40, 50], [50, 50], [50, 90]].map(|both| both.map(text)) {
            let saved = saved(&inputs, &old);
            let (kept, dropped) = LockInputs::bind(&saved, Some(&old), &new);
            assert!(dropped.is_empty(), "{dropped:?}");
            inputs = kept;
        }
        assert_eq!(inputs.values, [InputValue::Int(wants)], "{changes:?}");
    }
}

#[test]
fn a_change_that_does_not_fit_is_refused_and_null_takes_one_back() {
    let lock = lock(vec![number("most", "Most", 5, 100), flag("on")]);
    let mut inputs = LockInputs::defaults(&lock);
    let int = |value| Some(InputValue::Int(value));
    for (refused, why) in [
        (change("Most", int(1)), "no input Most; it has most; on"),
        (change("most", int(101)), "most does not take"),
    ] {
        let said = inputs.change(&lock, &refused).expect_err(why).to_string();
        assert!(said.contains(why), "{said}");
        assert_eq!(inputs, LockInputs::defaults(&lock));
    }
    (inputs.change(&lock, &change("most", int(7)))).expect("fits");
    (inputs.change(&lock, &change("most", None))).expect("fits");
    assert_eq!(inputs, LockInputs::defaults(&lock));
}

#[test]
fn an_edited_text_reaches_the_one_in_force_by_name_and_only_tighter() {
    let up = |mut lock: LockDeclaration| {
        (lock.details.iter_mut()).for_each(|input| input.looser = Some(Looser::Up));
        lock
    };
    let old = up(lock(vec![
        number("Most", "Most", 5, 100),
        number("few", "Few", 5, 100),
        number("gone", "Gone", 5, 100),
        number("small", "Small", 5, 100),
    ]));
    // Another order, a first key, one input gone and one a switch now.
    let new = lock(vec![
        flag("small"),
        number("few", "Few", 9, 100),
        number("most", "Most", 4, 100),
    ]);
    let mut wanted = LockInputs::defaults(&new);
    (wanted.change(&new, &change("few", Some(InputValue::Int(2))))).expect("it takes it");
    let was = LockInputs::defaults(&old);
    let reached = was.tightened(&old, (&wanted, &new), |_| true);
    assert_eq!(reached.values, [4, 2, 5, 5].map(InputValue::Int));
}
