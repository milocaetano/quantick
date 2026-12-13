use super::*;

#[test]
fn a_refused_thread_writes_nothing_and_a_lifted_one_writes_again() {
    let refused = WritesRefused {
        hooks: vec!["QUANTICK_UI_STATE".to_owned()],
    };
    assert_eq!(guard_write(Path::new("ui-state.toml")), Ok(()));
    refuse_writes_on_this_thread(Some(refused.clone()));
    assert_eq!(guard_write(Path::new("ui-state.toml")), Err(refused));
    refuse_writes_on_this_thread(None);
    assert_eq!(guard_writes(&"workspace import"), Ok(()));
}

#[test]
fn a_refusal_names_every_unread_hook_and_the_build_that_reads_them() {
    let refused = WritesRefused {
        hooks: vec![
            "QUANTICK_LAYOUTS".to_owned(),
            "QUANTICK_UI_STATE".to_owned(),
        ],
    };
    assert_eq!(
        String::from(refused),
        "saving is off: QUANTICK_LAYOUTS, QUANTICK_UI_STATE set, which this build \
             does not read (capture hooks need a --features harness build)"
    );
}
