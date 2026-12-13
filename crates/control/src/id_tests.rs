use super::*;

#[test]
fn registry_ids_enforce_namespace_and_shape() {
    assert!(CapabilityId::new("extension.operation").is_ok());
    assert!(CapabilityId::new("operation").is_err());
    assert!(ModuleId::new("extension").is_ok());
    assert!(ModuleId::new("Extension").is_err());
    assert!(ModuleId::new("extension..operation").is_err());
}

#[test]
fn runtime_id_requires_canonical_128_bit_base64url() {
    let id = InstanceId::from_bytes([7; CONTROL_RUNTIME_ID_BYTES]);
    assert_eq!(id.as_str().len(), 22);
    assert_eq!(InstanceId::new(id.to_string()).unwrap(), id);
    assert!(InstanceId::new(format!("{}=", id.as_str())).is_err());
}
