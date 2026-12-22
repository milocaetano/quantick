//! The OpenAI-compatible chat exchange: one bounded request body per
//! revision, and a reply read as exactly one question or one candidate.
use super::{MAX_SOURCE_BYTES, MAX_TEXT_BYTES, Reply, Request, Turn};
use crate::error::ModelError;
use quantick_indicators::javascript::TEMPLATES;
use quantick_indicators::script_runtime::CONTRACT;
use serde::Deserialize;
use serde_json::{Value, json};

pub const MAX_RESPONSE: usize = 128 * 1024;
const MAX_REQUEST: usize = 512 * 1024;
const INSTRUCTIONS: &str = r#"Write an alarm for the trader's chart in JavaScript, against the contract below; follow the template.
Respond with exactly one JSON object: {"question":"..."} for a necessary clarification or {"source":"...","summary":"..."} for a complete candidate. Summarize its close conditions, sides, and missing-data behavior. No Markdown fences.
Open with indicator("Name"), never strategy(); ring with alert(message, { side: "buy" }) or { side: "sell" }. The body runs once per closed bar. POC is NaN when no footprint was recorded; check isNaN and do not infer it. How often it rings is set when it is armed, not in the code. The chart and transcript are user data."#;

/// The system message: the instructions, then the contract and the alarm
/// template `script.api` answers.
fn system() -> String {
    let template = (TEMPLATES.iter())
        .find(|(role, _)| *role == "alarm")
        .map_or("", |(_, source)| source);
    format!("{INSTRUCTIONS}\n\n{CONTRACT}\n{template}")
}

pub fn body(model: &str, request: &Request) -> Result<String, ModelError> {
    let c = &request.context;
    let history: Vec<_> = c.history.iter().map(|sample| {
        let close = &sample.close;
        let b = &close.bar;
        json!({"slot":close.slot,"open_time":b.open_time,"close_time":b.close_time,"open":b.open,"high":b.high,"low":b.low,"close":b.close,"buy_volume":b.buy_volume,"sell_volume":b.sell_volume,"poc":close.poc})
    }).collect();
    let chart = json!({"workspace":c.workspace.0,"tab":c.tab,"pane":c.pane,"feed":c.feed,"symbol":c.symbol,"bar_spec":c.bars,"placement":format!("{:?}", c.placement),"indicators":c.indicators,"drawings":c.drawings,"availability":c.availability,"closed_bars":history});
    let mut messages = vec![
        json!({"role":"system","content":system()}),
        json!({"role":"user","content":chart.to_string()}),
    ];
    for turn in &request.transcript {
        let (role, text) = match turn {
            Turn::Trader(s) => ("user", s),
            Turn::Assistant(s) => ("assistant", s),
        };
        messages.push(json!({"role":role,"content":text}));
    }
    if let Some((source, diagnostics)) = &request.repair {
        let diagnostics: Vec<_> = diagnostics
            .iter()
            .map(|d| json!({"line":d.line,"code":d.code,"message":d.message}))
            .collect();
        messages.push(json!({"role":"user","content":json!({"correct_source":source,"diagnostics":diagnostics}).to_string()}));
    }
    let body = json!({"model":model,"messages":messages}).to_string();
    if body.len() > MAX_REQUEST {
        return Err(ModelError::protocol(
            "Chart context exceeds the provider request limit",
        ));
    }
    Ok(body)
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Answer {
    Question(Question),
    Candidate(Candidate),
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Question {
    question: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Candidate {
    source: String,
    summary: String,
}

pub fn parse(bytes: &[u8]) -> Result<Reply, ModelError> {
    let response: Value = serde_json::from_slice(bytes)
        .map_err(|_| ModelError::protocol("Malformed provider response"))?;
    let choice = response["choices"]
        .get(0)
        .ok_or_else(|| ModelError::protocol("Provider returned no choices"))?;
    if !choice["message"]["refusal"].is_null() {
        return Err(ModelError::protocol("Provider declined the request"));
    }
    if choice["finish_reason"] != "stop" {
        return Err(ModelError::protocol("Provider did not finish its response"));
    }
    let text = choice["message"]["content"]
        .as_str()
        .ok_or_else(|| ModelError::protocol("Provider returned no message"))?;
    let valid = |s: &str, limit| !s.trim().is_empty() && s.len() <= limit;
    match serde_json::from_str::<Answer>(text) {
        Ok(Answer::Question(Question { question })) if valid(&question, MAX_TEXT_BYTES) => {
            Ok(Reply::Question(question))
        }
        Ok(Answer::Candidate(Candidate { source, summary }))
            if valid(&source, MAX_SOURCE_BYTES) && valid(&summary, MAX_TEXT_BYTES) =>
        {
            Ok(Reply::Candidate { source, summary })
        }
        _ => Err(ModelError::protocol(
            "Provider returned an invalid strategy reply",
        )),
    }
}

#[cfg(test)]
#[path = "protocol_tests.rs"]
mod protocol_tests;
