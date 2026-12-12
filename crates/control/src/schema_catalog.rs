//! Generated public wire contracts committed under `schemas/control`.

use serde_json::Value;

use crate::{
    cursor::{EventCursor, PageCursor},
    descriptor::InstanceDescriptor,
    error::ControlError,
    handshake::{HandshakeReply, HandshakeRequest, HandshakeResponse},
    registry::CapabilityDescriptor,
    schema::generated_schema,
    wire::{RequestEnvelope, ResponseEnvelope},
};

#[derive(Clone, Debug)]
pub struct PublicSchemaDocument {
    pub file_name: &'static str,
    pub schema: Value,
}

#[derive(Clone, Debug)]
pub struct PublicContractDocument {
    pub file_name: &'static str,
    pub document: Value,
    pub is_json_schema: bool,
}

pub fn public_schema_documents() -> Vec<PublicSchemaDocument> {
    vec![
        document::<CapabilityDescriptor>("capability-descriptor-v1.schema.json"),
        document::<ControlError>("control-error-v1.schema.json"),
        document::<EventCursor>("event-cursor-v1.schema.json"),
        document::<HandshakeRequest>("handshake-request-v1.schema.json"),
        document::<HandshakeReply>("handshake-reply-v1.schema.json"),
        document::<HandshakeResponse>("handshake-response-v1.schema.json"),
        document::<InstanceDescriptor>("instance-descriptor-v1.schema.json"),
        document::<PageCursor>("page-cursor-v1.schema.json"),
        document::<RequestEnvelope>("request-envelope-v1.schema.json"),
        document::<ResponseEnvelope>("response-envelope-v1.schema.json"),
    ]
}

/// The schemas plus the reference capability catalog, which only the
/// reference host (`fake`) registers.
#[cfg(any(test, feature = "fake"))]
pub fn public_contract_documents() -> Vec<PublicContractDocument> {
    let mut documents = public_schema_documents()
        .into_iter()
        .map(|schema| PublicContractDocument {
            file_name: schema.file_name,
            document: schema.schema,
            is_json_schema: true,
        })
        .collect::<Vec<_>>();
    #[allow(
        clippy::expect_used,
        reason = "the reference registry is a compiled-in fixture checked by tests"
    )]
    let registry =
        crate::fake::reference_registry().expect("reference capability registry must be valid");
    documents.push(PublicContractDocument {
        file_name: "reference-capabilities-v1.json",
        document: serde_json::json!({
            "catalog_version": 1,
            "capabilities": registry.capabilities().collect::<Vec<_>>(),
        }),
        is_json_schema: false,
    });
    documents
}

fn document<T: schemars::JsonSchema>(file_name: &'static str) -> PublicSchemaDocument {
    PublicSchemaDocument {
        file_name,
        schema: generated_schema::<T>(),
    }
}
