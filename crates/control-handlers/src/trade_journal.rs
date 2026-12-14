//! `trade.journal.export`: the Trades ledger's Export button, as a named call.
//!
//! The window gathers the rows, stamps the file from its clock and writes it
//! (`PaperOwner::export_journal`); this module is the call's shape: what it
//! answers and how each refusal reads. One write, one answer: the file path
//! and the row count.
//!
//! Rate class: a human or an agent asking for a file. Never per trade.

use quantick_control::error::{ControlError, codes};
use quantick_control::registry::{IdempotencyPolicy, RegistryError};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::admission::known_error;
use quantick_control_host::authority::{COCKPIT_PERMISSIONS, DURABLE, Spec};
use quantick_operability::{Mapping, Source, UiBehaviour};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec, dock_call, write_failed};
use crate::trade::{PaperHost, no_chart_open};
use crate::wire::readback::{EVERY_OPTIONAL_TEST, Expect, Readback, journal};
use quantick_control_host::authority::TRADE_MODULE_ID as MODULE_ID;

pub const EXPORT_CAPABILITY_ID: &str = "trade.journal.export";

/// What a finished export journals under; the payload is the answer.
pub const EXPORTED_EVENT_KIND: &str = "trade.journal.exported";

/// Takes nothing: the export covers what the ledger lists.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct JournalExportInput {}

/// The file the export wrote.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct JournalExportResult {
    /// Where the CSV landed, under the journal home.
    pub path: String,
    /// How many trades it lists.
    pub count: u64,
}

/// Why the window did not write a file.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ExportRefusal {
    /// The window keeps no desk to export from.
    NoChart,
    /// The panel's export is still writing.
    Running,
    /// No saved or closed trade yet.
    Nothing,
    /// The file could not be written.
    Write(String),
}

impl ExportRefusal {
    fn error(self) -> ControlError {
        match self {
            Self::NoChart => no_chart_open(),
            Self::Running => write_failed(
                "export_running",
                "an export is already running; ask again when it lands".to_owned(),
            ),
            Self::Nothing => {
                let mut error = known_error(
                    codes::CAPABILITY_UNAVAILABLE,
                    "nothing to export yet - close a trade first",
                    false,
                );
                error.context.details = Some(serde_json::json!({ "code": "nothing_to_export" }));
                error
            }
            Self::Write(reason) => write_failed(
                "write_failed",
                format!("could not write the export: {reason}"),
            ),
        }
    }
}

impl<H: PaperHost + ?Sized> Call<H> for JournalExportInput {
    type Input = Self;
    type Answer = JournalExportResult;

    const SPEC: CallSpec = CallSpec::journaled(
        Spec {
            id: EXPORT_CAPABILITY_ID,
            module: MODULE_ID,
            title: "Export the trade journal to a CSV",
            description: "Writes every trade the Trades ledger lists - the saved history and this session's closed trades - to one new CSV under the journal home, and answers with its `path` and the trade `count`. Each call writes a new file. Refused with `details.code` export_running while the panel's export is still writing, nothing_to_export before any trade closed, or write_failed.",
            permissions: COCKPIT_PERMISSIONS,
            stale_input_safety: Some(
                "Each call writes a new file stamped with the time, so a repeat adds a second copy and removes nothing.",
            ),
            posture: DURABLE,
            pagination: None,
        },
        EXPORTED_EVENT_KIND,
    );

    fn run<A: JournalAccess>(
        _input: Self,
        host: &mut H,
        _cx: &mut CallCx<'_, A>,
    ) -> Result<JournalExportResult, ControlError> {
        let (path, count) = host
            .paper()
            .export_journal()
            .map_err(ExportRefusal::error)?;
        Ok(JournalExportResult {
            path: path.display().to_string(),
            count: count as u64,
        })
    }
}

/// Dock the call beside the trade calls.
///
/// # Errors
///
/// The capability is already docked.
pub fn register<H, A>(registry: &mut ActionRegistry<H, A>) -> Result<(), RegistryError>
where
    H: PaperHost + ?Sized,
    A: JournalAccess,
{
    dock_call::<JournalExportInput, _, _>(registry)
}

/// How a client reconciles an interrupted export: the journal names the file.
pub const READBACKS: &[Readback] = &[journal(
    EXPORT_CAPABILITY_ID,
    IdempotencyPolicy::Optional,
    EXPORTED_EVENT_KIND,
    "payload.path",
    "an event after the pre-call cursor names the file the export wrote",
    &[EVERY_OPTIONAL_TEST],
)
.replays(1, Expect::Stays, "{}")];

/// The UI behaviour this call performs, joined into the matrix by the manifest row.
pub const BEHAVIOURS: &[UiBehaviour] = &[UiBehaviour {
    id: "trade.journal.export",
    title: "Export the trade journal to a CSV file",
    reach: "the Trades ledger's Export button",
    keys: &[(Source::Authored, "the Trades ledger Export button")],
    mapping: Mapping::Capabilities(&[EXPORT_CAPABILITY_ID]),
}];

#[cfg(test)]
#[path = "trade_journal_tests.rs"]
mod trade_journal_tests;
