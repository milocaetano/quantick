use super::*;

/// Every name the root reads is declared: here as configuration, or in
/// `window` as a gated hook. Nothing is read that the registry cannot name.
#[test]
fn every_launch_read_is_declared() {
    let mut reads = Vec::new();
    let _ = LaunchConfig::capture(|name| {
        reads.push(name.to_owned());
        None
    });
    let declared: Vec<&str> = HOOKS
        .iter()
        .chain(window::HOOKS)
        .map(|spec| spec.name)
        .collect();
    for name in &reads {
        assert!(
            declared.contains(&name.as_str()),
            "{name} is read at launch but declared nowhere"
        );
    }
    for spec in HOOKS {
        assert!(reads.iter().any(|name| name == spec.name), "{}", spec.name);
    }
}
