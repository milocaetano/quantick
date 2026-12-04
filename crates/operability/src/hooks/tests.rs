use super::*;

const SCENARIO: &[HookSpec] = &[HookSpec::new("QUANTICK_B"), HookSpec::new("QUANTICK_A")];
const OTHER: &[HookSpec] = &[HookSpec::new("QUANTICK_C")];
const OWNERS: &[(&str, &[HookSpec])] = &[("b.rs", SCENARIO), ("c.rs", OTHER)];

/// Each declared name is looked up exactly once, nothing undeclared is
/// asked, a non-Unicode value counts as unset, and a value changed after
/// capture changes nothing.
#[test]
fn capture_reads_each_declared_name_once() {
    let mut asked = Vec::new();
    let mut value = Some(std::ffi::OsString::from("1"));
    let inputs = CapturedInputs::capture(&OWNERS[..1], |name| {
        asked.push(name.to_owned());
        (name == "QUANTICK_A").then(|| value.take()).flatten()
    });
    assert_eq!(asked, ["QUANTICK_B", "QUANTICK_A"]);
    assert_eq!(inputs.var("QUANTICK_A").as_deref(), Some("1"));
    assert_eq!(inputs.var("QUANTICK_B"), None);
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStringExt;
        let lone_surrogate = std::ffi::OsString::from_wide(&[0xD800]);
        let inputs = CapturedInputs::capture(&OWNERS[..1], |_| Some(lone_surrogate.clone()));
        assert_eq!(inputs.var("QUANTICK_A"), None, "non-Unicode is unset");
    }
}

/// Pairs fill only the names they state; the rest are declared but unset.
#[test]
fn from_pairs_states_inputs_outright() {
    let inputs = CapturedInputs::from_pairs(OWNERS, &[("QUANTICK_C", "off")]);
    assert_eq!(inputs.var("QUANTICK_C").as_deref(), Some("off"));
    assert_eq!(inputs.var("QUANTICK_A"), None);
    assert_eq!(
        inputs.set_values().collect::<Vec<_>>(),
        [("QUANTICK_C", "off")]
    );
}

/// A name two owners declare is caught where the inputs are captured.
#[test]
#[cfg(debug_assertions)]
#[should_panic(expected = "QUANTICK_C is declared by two owners")]
fn a_name_two_owners_declare_panics_in_a_debug_build() {
    let _ = CapturedInputs::capture(&[("c.rs", OTHER), ("d.rs", OTHER)], |_| None);
}

/// Asking for a name no owner declared is a bug a debug build catches.
#[test]
#[cfg(debug_assertions)]
#[should_panic(expected = "QUANTICK_C is not a captured input")]
fn an_undeclared_name_panics_in_a_debug_build() {
    let _ = CapturedInputs::capture(&OWNERS[..1], |_| None).var("QUANTICK_C");
}

/// The catalog joins every owner's specs with its path in name order, and
/// `names` is the same set without paths.
#[test]
fn catalog_and_names_join_every_owner() {
    let owners = OWNERS;
    let joined: Vec<(&str, &str)> = catalog(owners)
        .into_iter()
        .map(|(path, spec)| (path, spec.name))
        .collect();
    assert_eq!(
        joined,
        [
            ("b.rs", "QUANTICK_A"),
            ("b.rs", "QUANTICK_B"),
            ("c.rs", "QUANTICK_C")
        ]
    );
    assert_eq!(
        names(owners).into_iter().collect::<Vec<_>>(),
        ["QUANTICK_A", "QUANTICK_B", "QUANTICK_C"]
    );
}
