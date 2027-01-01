//! The contract of the retired deal recorder, kept only because `v0.1.0` published it.
//!
//! Nothing records a deal counter and `feed.deal_recording.set` answers
//! `control.capability_retired`. The documents it published stay generated, and
//! `feed.status` keeps the field that carried [`DealRecordingSnapshot`], always `null`, until a
//! later release baseline lets them go (control contract, section 2.2).

use quantick_control::schema::generated_schema;
use quantick_control::wire::WireU64;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The retired capability's id.
pub const SET_CAPABILITY_ID: &str = "feed.deal_recording.set";

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
pub struct DealRecordingInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab_id: Option<WireU64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub load_day: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record_by_default: Option<bool>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DealRecordingSnapshot {
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub since_unix_ms: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_reading_unix_ms: Option<i64>,
    pub record_by_default: bool,
    pub counter_stale: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_deals: Option<WireU64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    pub samples_written: WireU64,
    pub deal_count_available: bool,
    pub recorded_days: Vec<RecordedDaySnapshot>,
    pub loaded_days: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RecordedDaySnapshot {
    pub day: String,
    pub first_unix_ms: i64,
    pub last_unix_ms: i64,
    pub session_deals: WireU64,
    pub samples: WireU64,
    pub from_open: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct DealRecordingResult {
    pub tab_id: WireU64,
    pub symbol: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recording: Option<DealRecordingSnapshot>,
}

/// The retired call's two published documents.
#[must_use]
pub fn documents() -> Vec<(&'static str, Value)> {
    vec![
        (
            "feed-deal-recording-set-input-v1.schema.json",
            generated_schema::<DealRecordingInput>(),
        ),
        (
            "feed-deal-recording-set-result-v1.schema.json",
            generated_schema::<DealRecordingResult>(),
        ),
    ]
}
