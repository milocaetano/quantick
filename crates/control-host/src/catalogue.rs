//! The snapshot-scope catalogue: every scope a projection registry declares,
//! as the contract publishes it in `describe` and checks a grant against.
//!
//! It sits between the two halves of this crate — built from a
//! [`ProjectionRegistry`] once, at contract construction, and read on every
//! request that names a scope — and belongs to neither admission nor
//! projection.

use std::collections::{BTreeMap, BTreeSet};

use quantick_control::{
    id::{ModuleId, PermissionId, SnapshotScopeId},
    limits::CONTROL_MAX_SNAPSHOT_SCOPES,
    registry::{PermissionDescriptor, RegistryError},
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::projection::ProjectionRegistry;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SnapshotScopeDescriptor {
    pub id: SnapshotScopeId,
    pub module_id: ModuleId,
    pub schema_version: u32,
    pub title: String,
    pub description: String,
    pub required_permissions: BTreeSet<PermissionId>,
    pub schema: Value,
}

/// Every snapshot scope a projection registry declares, as the contract
/// publishes it (sorted by ID), and the permissions each one needs. A scope
/// naming a permission the authority table does not know is refused.
pub type SnapshotScopeCatalogue = (
    BTreeMap<SnapshotScopeId, BTreeSet<PermissionId>>,
    Vec<SnapshotScopeDescriptor>,
);

/// Build the [`SnapshotScopeCatalogue`] of `projections` against the
/// registered `permissions`.
pub fn snapshot_scope_catalogue<H: ?Sized + 'static>(
    projections: &ProjectionRegistry<H>,
    permissions: &[PermissionDescriptor],
) -> Result<SnapshotScopeCatalogue, RegistryError> {
    let mut scope_permissions = BTreeMap::new();
    let mut snapshot_scopes = Vec::new();
    for descriptor in projections.descriptors() {
        let required_permissions = descriptor.required_permissions.clone();
        for permission in &required_permissions {
            if !permissions.iter().any(|known| known.id == *permission) {
                return Err(RegistryError::Unknown {
                    kind: "permission",
                    id: permission.to_string(),
                });
            }
        }
        scope_permissions.insert(descriptor.scope_id.clone(), required_permissions.clone());
        snapshot_scopes.push(SnapshotScopeDescriptor {
            id: descriptor.scope_id.clone(),
            module_id: descriptor.module_id.clone(),
            schema_version: descriptor.schema_version,
            title: descriptor.title.clone(),
            description: descriptor.description.clone(),
            required_permissions,
            schema: descriptor.schema.clone(),
        });
    }
    snapshot_scopes.sort_by(|left, right| left.id.cmp(&right.id));
    Ok((scope_permissions, snapshot_scopes))
}

/// Every scope in `snapshot_scopes` this grant already reaches, in the order
/// given (the catalogue's, sorted by scope ID) and capped at what one capture
/// may carry.
pub fn readable_scopes(
    snapshot_scopes: &[SnapshotScopeDescriptor],
    grant: &BTreeSet<PermissionId>,
) -> Vec<SnapshotScopeId> {
    snapshot_scopes
        .iter()
        .filter(|descriptor| descriptor.required_permissions.is_subset(grant))
        .map(|descriptor| descriptor.id.clone())
        .take(CONTROL_MAX_SNAPSHOT_SCOPES)
        .collect()
}

#[cfg(test)]
#[path = "catalogue_tests.rs"]
mod catalogue_tests;
