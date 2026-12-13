//! The request loop: lines in, answers out.
//!
//! [`McpServer`] owns one [`ControlLink`] and the fixed tool list, and turns
//! each inbound JSON-RPC line into at most one outbound frame. It writes
//! nothing but frames to its output: diagnostics belong on standard error,
//! and the binary in `main.rs` is what wires the two streams.

use std::io::{self, BufRead, Write};

use quantick_control::limits::CONTROL_MAX_REQUEST_BYTES;

use serde_json::{Map, Value, json};

use crate::{
    jsonrpc::{self, INVALID_PARAMS, INVALID_REQUEST, METHOD_NOT_FOUND, Message, RpcError},
    link::ControlLink,
    protocol::{LATEST_PROTOCOL_VERSION, SERVER_NAME, SERVER_TITLE, Tool, negotiate},
    tools::{self, ANALYST_PROFILE, ANNOTATOR_PROFILE, COCKPIT_PROFILE, OBSERVER_PROFILE},
};

/// Opt back into publishing every tool's `outputSchema` in `tools/list`.
///
/// Those schemas are four fifths of that frame's bytes, and a client that
/// forwards the tool list to a model pays for them again on every request it
/// makes for the rest of the session. Nothing is hidden by leaving them out:
/// each result still carries its `structured_content`, a `capability_id`
/// lookup reports the registry entry that answered, and the contract fixes the
/// envelope. So the frame omits them, and a client that validates against
/// them sets this variable to `1`.
pub const PUBLISH_OUTPUT_SCHEMAS_ENV: &str = "QUANTICK_MCP_OUTPUT_SCHEMAS";

/// Whether this process publishes output schemas. Read once, when the server
/// is built, so one connection's tool list cannot change shape mid-session.
fn publish_output_schemas() -> bool {
    matches!(
        std::env::var(PUBLISH_OUTPUT_SCHEMAS_ENV).as_deref(),
        Ok("1")
    )
}

/// The tool list as the wire carries it. `tools::tools` stays the single
/// owner of what each schema *is*; this decides only what a frame repeats.
fn published_tools(tools: Vec<Tool>, with_output_schemas: bool) -> Vec<Tool> {
    if with_output_schemas {
        return tools;
    }
    tools
        .into_iter()
        .map(|tool| Tool {
            output_schema: None,
            ..tool
        })
        .collect()
}

/// The instructions a client shows its model. ADR 0001 §7: the connection
/// rule, the read-before-act rule, the instance-selection rule and the
/// authority boundary all sit inside the first 512 characters, because that
/// is what a client is sure to surface.
/// What the client tells the model about this server. It states the
/// connection's *own* authority, because a fixed sentence claiming read-only
/// beside a tool list that writes is a guardrail pointing the wrong way.
#[must_use]
pub fn instructions(profile_ceiling: &str) -> String {
    instructions_with_recovery(profile_ceiling, false)
}

fn instructions_with_recovery(profile_ceiling: &str, allow_recovery: bool) -> String {
    let authority = if profile_ceiling == COCKPIT_PROFILE {
        if allow_recovery {
            "Authority: cockpit profile with explicit --allow-recovery. Recovery is requested; the window must also grant cockpit.recover. Feed reload/source changes rebuild timelines, close paper positions and disarm strategies. Read, annotation, layout and feed operations remain subject to grants. Alert deletion and history clearing require --allow-alert-delete and the separate cockpit.alert.delete grant. Order placement is unavailable. Call quantick_describe to inspect effective scopes; ungranted capabilities are refused."
        } else {
            "Authority: cockpit profile. It may read, annotate, manage layout and reconnect feeds, subject to the window's grants. Recovery is excluded by default: feed reload/source changes also require --allow-recovery and the window's cockpit.recover grant; they rebuild timelines, close paper positions and disarm strategies. Alert deletion and history clearing require --allow-alert-delete and the separate cockpit.alert.delete grant. Order placement is unavailable. Call quantick_describe to inspect effective scopes; ungranted capabilities are refused."
        }
    } else if profile_ceiling == ANNOTATOR_PROFILE {
        "Authority: this connection holds the annotator profile - it reads, and it may add labels, arrows and zones to the chart, raise a notification, and attach a compiled indicator. Everything it adds is visibly attributed to this client and removable in one action by the trader; nothing can delete the trader's own work, change the layout, or touch an order. The window grants each scope: a capability the trader did not grant is refused."
    } else if profile_ceiling == ANALYST_PROFILE {
        "Authority: the analyst profile is read-only - no tool changes the chart, orders or settings, and write capability IDs are refused. It reads what the observer may not: the paper account, the trader's own text, redacted diagnostic logs, evidence bundles and screenshots. The window grants each of those scopes separately: one the trader did not grant is refused."
    } else {
        "Authority: the observer profile is read-only; no tool changes the chart, orders or settings, and write capability IDs are refused."
    };
    format!(
        "Quantick observer. Connects to a Quantick desktop instance that is ALREADY running with Local agent access enabled; it never starts Quantick. Read before you act: call quantick_describe first. Instances: with one live instance every tool targets it; with several, pass instance_id (quantick_describe without it lists them) - nothing is chosen silently. {authority} Values are exact decimal strings; timestamps name their unit (_unix_ms). Errors carry a stable control.* code and next steps: branch on the code."
    )
}

/// How many leading characters of [`INSTRUCTIONS`] must already state the
/// four rules; pinned by a test.
pub const INSTRUCTIONS_LEAD_CHARS: usize = 512;

pub struct McpServer {
    link: Box<dyn ControlLink>,
    /// The ceiling this connection asked for, which decides both the tool
    /// list and what the instructions claim about its authority.
    profile_ceiling: &'static str,
    allow_recovery: bool,
    allow_indicators: bool,
    tools: Vec<Tool>,
    protocol_version: Option<&'static str>,
    initialized: bool,
}

impl McpServer {
    /// A server over one link, advertising the tool list for one profile
    /// ceiling. The ceiling is known when the adapter starts (contract §8).
    pub fn new(link: Box<dyn ControlLink>, profile_ceiling: &str) -> Self {
        Self::new_with_recovery(link, profile_ceiling, false)
    }

    /// Advertise the explicitly requested recovery ceiling; the gateway
    /// still intersects every requested permission with the window grant.
    pub fn new_with_recovery(
        link: Box<dyn ControlLink>,
        profile_ceiling: &str,
        allow_recovery: bool,
    ) -> Self {
        Self::new_with_opt_ins(link, profile_ceiling, allow_recovery, false, false)
    }

    /// Explicit sensitive scopes still require matching grants in the window.
    pub fn new_with_opt_ins(
        link: Box<dyn ControlLink>,
        profile_ceiling: &str,
        allow_recovery: bool,
        allow_alert_delete: bool,
        allow_indicators: bool,
    ) -> Self {
        // The ceiling decides what the client is offered and what it is told,
        // and anything the adapter cannot request is treated as the read-only
        // floor. The tool list is built from the *same* normalized value as
        // the instructions: an unrecognised ceiling that produced a
        // destructive, open-world `quantick_invoke` beside instructions
        // promising read-only would point the guardrail the wrong way.
        //
        // Every ceiling the adapter accepts is named here, or normalizing
        // takes tools away from a grant that reaches them: `cockpit` fell
        // through to the floor and lost the annotate tier, and would now lose
        // the private reads as well.
        let profile_ceiling = match profile_ceiling {
            COCKPIT_PROFILE => COCKPIT_PROFILE,
            ANNOTATOR_PROFILE => ANNOTATOR_PROFILE,
            ANALYST_PROFILE => ANALYST_PROFILE,
            _ => OBSERVER_PROFILE,
        };
        Self {
            link,
            profile_ceiling,
            allow_recovery: allow_recovery && profile_ceiling == COCKPIT_PROFILE,
            allow_indicators: allow_indicators && profile_ceiling == COCKPIT_PROFILE,
            tools: published_tools(
                tools::tools_with_sensitive_edits(
                    profile_ceiling,
                    allow_recovery || allow_alert_delete || allow_indicators,
                ),
                publish_output_schemas(),
            ),
            protocol_version: None,
            initialized: false,
        }
    }

    /// The negotiated protocol version, once `initialize` has been answered.
    pub fn protocol_version(&self) -> Option<&'static str> {
        self.protocol_version
    }

    /// Whether the client has sent `notifications/initialized`.
    pub fn is_initialized(&self) -> bool {
        self.initialized
    }

    /// Handle one inbound line. `None` means nothing is written back: an
    /// empty line, a notification, or a stray response.
    pub fn handle_line(&mut self, line: &str) -> Option<Value> {
        let line = line.trim();
        if line.is_empty() {
            return None;
        }
        match jsonrpc::parse(line) {
            Err(error) => Some(jsonrpc::failure(None, &error)),
            Ok(Message::Notification { method, .. }) => {
                self.on_notification(&method);
                None
            }
            Ok(Message::Response { .. }) => None,
            Ok(Message::Malformed { id, reason }) => Some(jsonrpc::failure(
                Some(&id),
                &RpcError::new(jsonrpc::INVALID_REQUEST, reason),
            )),
            Ok(Message::Request { id, method, params }) => {
                Some(match self.on_request(&method, params) {
                    Ok(result) => jsonrpc::success(&id, result),
                    Err(error) => jsonrpc::failure(Some(&id), &error),
                })
            }
        }
    }

    /// Run until the input closes. Every outbound frame is one line; the
    /// writer is flushed after each so a client waiting on a reply never
    /// waits on a buffer. A line is read into a bounded buffer: one that
    /// overflows the request limit, or is not UTF-8, is answered with a parse
    /// error and skipped — it never ends the session and never allocates
    /// without bound, the same discipline as the control plane's framing.
    pub fn serve(&mut self, mut input: impl BufRead, mut output: impl Write) -> io::Result<()> {
        let mut buffer = Vec::with_capacity(4096);
        loop {
            buffer.clear();
            let read = read_bounded_line(&mut input, &mut buffer, MCP_FRAME_MAX_BYTES)?;
            let frame = match read {
                LineRead::Closed => return Ok(()),
                LineRead::TooLong => Some(jsonrpc::failure(
                    None,
                    &RpcError::new(
                        jsonrpc::PARSE_ERROR,
                        format!("line exceeds {MCP_FRAME_MAX_BYTES} bytes"),
                    ),
                )),
                LineRead::Line => match std::str::from_utf8(&buffer) {
                    Ok(line) => self.handle_line(line),
                    Err(_) => Some(jsonrpc::failure(
                        None,
                        &RpcError::new(jsonrpc::PARSE_ERROR, "line is not UTF-8"),
                    )),
                },
            };
            if let Some(frame) = frame {
                serde_json::to_writer(&mut output, &frame)?;
                output.write_all(b"\n")?;
                output.flush()?;
            }
        }
    }

    fn on_notification(&mut self, method: &str) {
        if method == "notifications/initialized" {
            self.initialized = true;
        }
        // Cancellation and progress notifications carry nothing this server
        // can act on: every call is answered synchronously.
    }

    fn on_request(&mut self, method: &str, params: Option<Value>) -> Result<Value, RpcError> {
        match method {
            "initialize" => {
                let requested = params
                    .as_ref()
                    .and_then(|params| params.get("protocolVersion"))
                    .and_then(Value::as_str)
                    .unwrap_or(LATEST_PROTOCOL_VERSION);
                let version = negotiate(requested);
                self.protocol_version = Some(version);
                Ok(json!({
                    "protocolVersion": version,
                    "capabilities": { "tools": { "listChanged": false } },
                    "serverInfo": {
                        "name": SERVER_NAME,
                        "title": SERVER_TITLE,
                        "version": env!("CARGO_PKG_VERSION"),
                    },
                    "instructions": format!("{} {}", instructions_with_recovery(self.profile_ceiling, self.allow_recovery), if self.allow_indicators { "Native indicator edits are requested via --allow-indicators; cockpit.indicators must also be granted in the window. Add, configure, hide or remove saved native indicators and their layout mirrors, and hide or remove script indicators, including user-created entries. Removed entries and overwritten settings have no undo." } else { "Native indicator edits and script hiding or removal are excluded: they require --profile cockpit --allow-indicators and the window cockpit.indicators grant." }),
                }))
            }
            "ping" => Ok(json!({})),
            _ if self.protocol_version.is_none() => Err(RpcError::new(
                INVALID_REQUEST,
                "initialize must be the first request on this connection",
            )),
            "tools/list" => Ok(json!({ "tools": self.tools })),
            "tools/call" => {
                let params = params.ok_or_else(|| {
                    RpcError::new(INVALID_PARAMS, "tools/call needs params with a tool name")
                })?;
                let name = params
                    .get("name")
                    .and_then(Value::as_str)
                    .ok_or_else(|| RpcError::new(INVALID_PARAMS, "tools/call needs a tool name"))?;
                let arguments = params
                    .get("arguments")
                    .cloned()
                    .unwrap_or_else(|| Value::Object(Map::new()));
                let result = tools::call(self.link.as_mut(), name, arguments)?;
                serde_json::to_value(result).map_err(|error| {
                    RpcError::new(
                        jsonrpc::INTERNAL_ERROR,
                        format!("tool result serialization failed: {error}"),
                    )
                })
            }
            _ => Err(RpcError::new(
                METHOD_NOT_FOUND,
                format!("method not found: {method}"),
            )),
        }
    }
}

enum LineRead {
    Line,
    TooLong,
    Closed,
}

/// The JSON-RPC envelope around a control payload — `jsonrpc`, `id`,
/// `method`, `params.name`, `params.arguments` and the routing property — so
/// a payload the gateway itself accepts is never refused here for its
/// wrapping.
const MCP_FRAME_WRAPPER_SLACK_BYTES: usize = 4096;
/// One standard-input line at most: the control request bound plus the
/// wrapper.
const MCP_FRAME_MAX_BYTES: usize = CONTROL_MAX_REQUEST_BYTES + MCP_FRAME_WRAPPER_SLACK_BYTES;

/// Read one `\n`-terminated line into `buffer`, at most `limit` bytes. A
/// longer line is consumed to its end and reported as too long, so the next
/// line starts clean; end of input with nothing read is `Closed`.
fn read_bounded_line(
    input: &mut impl BufRead,
    buffer: &mut Vec<u8>,
    limit: usize,
) -> io::Result<LineRead> {
    let mut too_long = false;
    loop {
        let available = match input.fill_buf() {
            Ok(available) => available,
            // A signal during the blocking read does not end the session;
            // std's own line readers retry it too.
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        if available.is_empty() {
            return Ok(if buffer.is_empty() && !too_long {
                LineRead::Closed
            } else if too_long {
                LineRead::TooLong
            } else {
                LineRead::Line
            });
        }
        let (chunk, done) = match available.iter().position(|byte| *byte == b'\n') {
            Some(newline) => (&available[..newline], true),
            None => (available, false),
        };
        let consumed = chunk.len() + usize::from(done);
        if !too_long {
            if buffer.len() + chunk.len() > limit {
                too_long = true;
                buffer.clear();
            } else {
                buffer.extend_from_slice(chunk);
            }
        }
        input.consume(consumed);
        if done {
            return Ok(if too_long {
                LineRead::TooLong
            } else {
                LineRead::Line
            });
        }
    }
}

#[cfg(test)]
#[path = "server_tests.rs"]
mod server_tests;
