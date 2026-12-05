//! Generated observer contracts committed under `schemas/control`.

use quantick_control_handlers::observer::OBSERVER_PROFILE_ID;
use serde_json::{Value, json};

pub(crate) use quantick_control_handlers::schema_documents::documents;

pub(crate) fn capability_catalog() -> Value {
    let contract = super::inventory::standard_contract().expect("observer contract is valid");
    let default_scopes = contract.default_grant();
    let description = contract.describe(
        quantick_control::id::InstanceId::from_bytes([0; 16]),
        quantick_control::id::ProfileId::new(OBSERVER_PROFILE_ID)
            .expect("static observer profile is valid"),
        default_scopes.clone(),
        quantick_control::handshake::ProtocolLimits::default(),
    );
    json!({
        "catalog_version": 1,
        "profile_id": OBSERVER_PROFILE_ID,
        "default_scopes": default_scopes,
        "modules": description.modules,
        "profiles": description.profiles,
        "permissions": description.permissions,
        "capabilities": description.capabilities,
        "snapshot_scopes": description.snapshot_scopes,
    })
}
