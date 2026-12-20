//! Construction of identifiers that are compile-time constants.

use quantick_control::id::IdValidationError;
use quantick_control_host::projection::ProjectionRegistryError;

/// Turns a rejected constant identifier into a registry refusal, so
/// registration reports it instead of panicking.
pub(crate) fn registry_id<T>(
    id: Result<T, IdValidationError>,
) -> Result<T, ProjectionRegistryError> {
    id.map_err(|error| ProjectionRegistryError::InvalidDescriptor(error.to_string()))
}

pub(crate) use quantick_control_wire::held::{Invariant, static_id};
