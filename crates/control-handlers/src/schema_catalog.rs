//! Every observer schema the handler families publish under
//! `schemas/control`: the families' own documents and the chart window's
//! input, which the chart read declares beside its handler.

use quantick_control::schema::generated_schema;

use crate::schema_documents::SchemaDocument;
use crate::wire::chart::ChartWindowInput;

/// The documents the `app` owner publishes, in the order they are generated.
pub fn documents() -> Vec<SchemaDocument> {
    let mut documents = crate::schema_documents::documents();
    documents.push(SchemaDocument {
        file_name: "observer-chart-window-input-v1.schema.json",
        schema: generated_schema::<ChartWindowInput>(),
    });
    documents
}

#[cfg(test)]
#[path = "published_schema_compatibility_tests.rs"]
mod published_schema_compatibility_tests;
