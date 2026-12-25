//! The app's own build identity, as `describe` reports it to a client.

#[test]
fn describe_reports_this_build() {
    let contract = quantick_shell_runtime::control_hosting::docs::standard_contract::<
        crate::app::ControlWindow,
        super::super::registry::Lens,
    >()
    .expect("the registry builds");
    let description = contract.describe(
        quantick_control::id::InstanceId::from_bytes([0; 16]),
        quantick_control::id::ProfileId::new(quantick_control_host::authority::OBSERVER_PROFILE_ID)
            .expect("a static profile id"),
        contract.default_grant(),
        quantick_control::handshake::ProtocolLimits::default(),
    );
    assert_eq!(description.application_version, env!("CARGO_PKG_VERSION"));
    let commit = crate::launch::GIT_COMMIT.unwrap_or("unknown");
    assert_eq!(description.application_commit, commit);
}
