use super::*;

fn valid_descriptor() -> InstanceDescriptor {
    InstanceDescriptor {
        descriptor_version: INSTANCE_DESCRIPTOR_VERSION,
        instance_id: InstanceId::from_bytes([1; 16]),
        process_nonce: ProcessNonce::from_bytes([2; 16]),
        process_id: 42,
        process_started_at_unix_ms: 1_700_000_000_000,
        application_version: "0.1.0".to_owned(),
        application_commit: "abc123".to_owned(),
        protocol_versions: ProtocolVersionRange::new(1, 1).unwrap(),
        transport: INSTANCE_DESCRIPTOR_TRANSPORT.to_owned(),
        host: INSTANCE_DESCRIPTOR_HOST.to_owned(),
        port: 31_337,
        bearer_token: BearerToken::from_bytes([3; 32]),
        published_at_unix_ms: 1_700_000_000_100,
    }
}

#[test]
fn descriptor_is_strict_loopback_and_bounded() {
    let descriptor = valid_descriptor();
    descriptor.validate().unwrap();
    assert_eq!(
        descriptor.file_name(),
        format!("{}.json", descriptor.instance_id)
    );
    assert!(serde_json::to_vec(&descriptor).unwrap().len() < CONTROL_DESCRIPTOR_MAX_BYTES);
}

#[test]
fn descriptor_rejects_endpoint_and_version_substitution() {
    let mut descriptor = valid_descriptor();
    descriptor.host = "localhost".to_owned();
    assert!(descriptor.validate().is_err());
    descriptor.host = INSTANCE_DESCRIPTOR_HOST.to_owned();
    descriptor.transport = "http".to_owned();
    assert!(descriptor.validate().is_err());
    descriptor.transport = INSTANCE_DESCRIPTOR_TRANSPORT.to_owned();
    descriptor.descriptor_version += 1;
    assert!(descriptor.validate().is_err());
}

#[test]
fn unknown_fields_are_rejected() {
    let mut value = serde_json::to_value(valid_descriptor()).unwrap();
    value["command"] = serde_json::json!("quantick --start");
    assert!(serde_json::from_value::<InstanceDescriptor>(value).is_err());
}
