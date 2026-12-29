use quantick_indicators::{InputDetails, InputSpec};

use super::*;

/// `Most` keyed `name`, up to `max`, one value per asset.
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

/// A lock that declares `inputs`; those of `per_asset` take one value each.
fn lock(inputs: Vec<InputSpec>, per_asset: &[&str]) -> LockDeclaration {
    LockDeclaration {
        title: "A".to_owned(),
        details: (inputs.iter())
            .map(|spec| InputDetails {
                per_asset: per_asset.contains(&spec.name()),
                ..InputDetails::default()
            })
            .collect(),
        inputs,
        reads: Vec::new(),
        standing: false,
    }
}

fn change(name: &str, asset: Option<&str>, value: Option<InputValue>) -> InputChange {
    InputChange {
        name: name.to_owned(),
        asset: asset.map(str::to_owned),
        value,
    }
}

fn saved(inputs: &LockInputs, lock: &LockDeclaration) -> SavedLock {
    let mut saved = SavedLock {
        script: "a.js".to_owned(),
        source: String::new(),
        names: Vec::new(),
        inputs: Vec::new(),
        unset: Vec::new(),
        counts: false,
        assets: BTreeMap::new(),
    };
    inputs.save(lock, &mut saved);
    saved
}

#[test]
fn an_edited_text_keeps_the_values_it_still_takes_and_says_the_rest() {
    let int = |value: i64| InputValue::Int(value);
    let old = lock(vec![number("most", "Most", 5, 100), flag("on")], &["most"]);
    let mut inputs = LockInputs::defaults(&old);
    for change in [
        change("most", None, Some(int(50))),
        change("most", Some("WIN"), Some(int(60))),
        change("on", None, Some(InputValue::Bool(true))),
    ] {
        inputs.change(&old, &change).expect("it takes it");
    }
    let saved = saved(&inputs, &old);
    // What the new text declares, then the common values, what WIN has of its
    // own, and what is dropped.
    type Row = (
        LockDeclaration,
        Vec<InputValue>,
        Option<i64>,
        Vec<&'static str>,
    );
    let on = InputValue::Bool(true);
    let rows: [(&str, Row); 6] = [
        (
            "a new label and another order",
            (
                lock(
                    vec![flag("on"), number("most", "Farthest", 7, 100)],
                    &["most"],
                ),
                vec![on.clone(), int(50)],
                Some(60),
                vec![],
            ),
        ),
        (
            "a lower limit",
            (
                lock(vec![number("most", "Most", 5, 55), flag("on")], &["most"]),
                vec![int(50), on.clone()],
                None,
                vec!["most for WIN = 60: the input does not take it now"],
            ),
        ),
        (
            "another kind",
            (
                lock(vec![flag("most"), flag("on")], &["most"]),
                vec![InputValue::Bool(false), on.clone()],
                None,
                vec![
                    "most = 50: the input does not take it now",
                    "most for WIN = 60: the input does not take it now",
                ],
            ),
        ),
        (
            "another key",
            (
                lock(vec![number("far", "Far", 5, 100), flag("on")], &["far"]),
                vec![int(5), on.clone()],
                None,
                vec![
                    "most = 50: the text has no such input now",
                    "most for WIN = 60: the text has no such input now",
                ],
            ),
        ),
        (
            "one value for every asset",
            (
                lock(vec![number("most", "Most", 5, 100), flag("on")], &[]),
                vec![int(50), on],
                None,
                vec!["most for WIN = 60: it has one value for every asset now"],
            ),
        ),
        (
            "nothing left",
            (
                lock(vec![], &[]),
                vec![],
                None,
                vec![
                    "most = 50: the text has no such input now",
                    "on = true: the text has no such input now",
                    "most for WIN = 60: the text has no such input now",
                ],
            ),
        ),
    ];
    for (name, (new, common, win, says)) in rows {
        let (kept, dropped) = LockInputs::bind(&saved, Some(&old), &new);
        assert_eq!(kept.common, common, "{name}");
        let own = kept.assets.get("WIN").map(|own| own["most"].clone());
        assert_eq!(own, win.map(int), "{name}");
        let told: Vec<_> = dropped.iter().map(ToString::to_string).collect();
        assert_eq!(told, says, "{name}");
    }
}

#[test]
fn a_value_never_changed_follows_the_default_and_a_first_key_keeps_the_rest() {
    let old = lock(
        vec![number("Most", "Most", 5, 100), number("Few", "Few", 1, 100)],
        &[],
    );
    let mut inputs = LockInputs::defaults(&old);
    inputs
        .change(&old, &change("Few", None, Some(InputValue::Int(2))))
        .expect("it takes it");
    let mut saved = saved(&inputs, &old);
    let new = lock(
        vec![number("most", "Most", 9, 100), number("few", "Few", 3, 100)],
        &[],
    );
    let kept = |saved: &SavedLock, was: Option<&LockDeclaration>| {
        let (kept, dropped) = LockInputs::bind(saved, was, &new);
        (kept.common, dropped.len())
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
        let old = lock(inputs, &["Few"]);
        let mut inputs = LockInputs::defaults(&old);
        for (name, asset, value) in [
            ("few", None, 7),
            ("Few", None, 50),
            ("Few", Some("WIN"), 60),
        ] {
            let change = change(name, asset, Some(InputValue::Int(value)));
            inputs.change(&old, &change).expect("it takes it");
        }
        let saved = self::saved(&inputs, &old);
        assert_eq!(kept(&saved, Some(&old)), (values([9, 7]), 2));
        let new = lock(vec![number("few", "Few", 3, 100)], &["few"]);
        assert!(
            LockInputs::bind(&saved, Some(&old), &new)
                .0
                .assets
                .is_empty()
        );
    }
}

#[test]
fn a_value_that_was_set_stays_when_the_default_passes_through_it() {
    let text = |default| lock(vec![number("most", "Most", default, 100)], &[]);
    let set = |value: Option<i64>| change("most", None, value.map(InputValue::Int));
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
        assert_eq!(inputs.common, [InputValue::Int(wants)], "{changes:?}");
    }
}

#[test]
fn a_change_that_does_not_fit_is_refused_and_null_takes_one_back() {
    let lock = lock(vec![number("most", "Most", 5, 100), flag("on")], &["most"]);
    let mut inputs = LockInputs::defaults(&lock);
    let int = |value| Some(InputValue::Int(value));
    for (refused, why) in [
        (
            change("Most", None, int(1)),
            "no input Most; it has most; on",
        ),
        (change("most", None, int(101)), "most does not take"),
        (
            change("on", Some("WIN"), Some(InputValue::Bool(true))),
            "one value for every asset",
        ),
    ] {
        let said = inputs.change(&lock, &refused).expect_err(why).to_string();
        assert!(said.contains(why), "{said}");
        assert_eq!(inputs, LockInputs::defaults(&lock));
    }
    for at in 0..MAX_ASSETS {
        let own = change("most", Some(&at.to_string()), int(1));
        inputs.change(&lock, &own).expect("room");
    }
    let more = change("most", Some("more"), int(1));
    let said = inputs.change(&lock, &more).expect_err("too many");
    assert_eq!(said, InputRefusal::TooManyAssets);
    for at in 0..MAX_ASSETS {
        let none = change("most", Some(&at.to_string()), None);
        inputs.change(&lock, &none).expect("taken off");
    }
    inputs
        .change(&lock, &change("most", None, int(7)))
        .expect("fits");
    inputs
        .change(&lock, &change("most", None, None))
        .expect("fits");
    assert_eq!(inputs, LockInputs::defaults(&lock));
}

#[test]
fn an_asset_without_a_value_of_its_own_waits_on_the_common_one() {
    let mut lock = lock(vec![number("most", "Most", 5, 100)], &["most"]);
    lock.details[0].looser = Some(Looser::Up);
    let inputs = |common: i64, win: Option<i64>| {
        let mut inputs = LockInputs::defaults(&lock);
        for (asset, value) in [(None, Some(common)), (Some("WIN"), win)] {
            let value = value.map(InputValue::Int);
            (inputs.change(&lock, &change("most", asset, value))).expect("it takes it");
        }
        inputs
    };
    // The common value and the one of WIN: in force, wanted, and what holds when
    // all wait, only the common one, only the one of WIN.
    type Pair = (i64, Option<i64>);
    let rows: [(Pair, Pair, [Pair; 3]); 7] = [
        ((5, None), (9, None), [(5, None), (5, None), (9, None)]),
        (
            (5, None),
            (9, Some(7)),
            [(5, Some(5)), (5, Some(7)), (9, Some(5))],
        ),
        (
            (5, None),
            (9, Some(3)),
            [(5, Some(3)), (5, Some(3)), (9, Some(3))],
        ),
        (
            (5, Some(3)),
            (5, None),
            [(5, Some(3)), (5, None), (5, Some(3))],
        ),
        ((5, Some(9)), (5, None), [(5, None); 3]),
        ((5, Some(9)), (3, Some(9)), [(3, Some(9)); 3]),
        (
            (5, Some(3)),
            (4, Some(8)),
            [(4, Some(3)), (4, Some(8)), (4, Some(3))],
        ),
    ];
    for (was, wanted, holds) in rows {
        let (before, now) = (inputs(was.0, was.1), inputs(wanted.0, wanted.1));
        for (waits, (common, win)) in ["all", "common", "WIN"].into_iter().zip(holds) {
            let held = LockInputs::waiting((&before, &lock), (&now, &lock), |asset, _| {
                waits == "all" || waits == asset.unwrap_or("common")
            });
            assert_eq!(held, inputs(common, win), "{was:?} to {wanted:?}: {waits}");
        }
    }
}

#[test]
fn an_edited_text_reaches_the_one_in_force_by_name_and_only_tighter() {
    let up = |mut lock: LockDeclaration| {
        (lock.details.iter_mut()).for_each(|input| input.looser = Some(Looser::Up));
        lock
    };
    let old = up(lock(
        vec![
            number("Most", "Most", 5, 100),
            number("few", "Few", 5, 100),
            number("gone", "Gone", 5, 100),
            number("small", "Small", 5, 100),
        ],
        &["few"],
    ));
    // Another order, a first key, one input gone and one a switch now.
    let new = lock(
        vec![
            flag("small"),
            number("few", "Few", 9, 100),
            number("most", "Most", 4, 100),
        ],
        &["few"],
    );
    let own = |asset, value| change("few", Some(asset), Some(InputValue::Int(value)));
    let mut wanted = LockInputs::defaults(&new);
    (wanted.change(&new, &own("WIN", 2))).expect("it takes it");
    // Its own looser value was taken off in the edited text.
    let mut was = LockInputs::defaults(&old);
    (was.change(&old, &own("BTC", 50))).expect("it takes it");
    let reached = was.tightened(&old, (&wanted, &new), |_, _| true);
    assert_eq!(reached.common, [4, 5, 5, 5].map(InputValue::Int));
    let few = BTreeMap::from([("few".to_owned(), InputValue::Int(2))]);
    assert_eq!(reached.assets, BTreeMap::from([("WIN".to_owned(), few)]));
}
