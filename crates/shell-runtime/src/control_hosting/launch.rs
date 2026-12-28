//! The control plane's opt-in launch scenarios: a mark, an annotation, a
//! notification or an evidence capture a scripted run asks for at boot.
//!
//! The application reads the `QUANTICK_CONTROL_*` hooks once, at launch,
//! through [`ControlLaunch::capture`]; what remains is pure state — which scenario is
//! still pending, how a request string becomes a capability call, and how
//! long an evidence capture waits for a screenshot — so it is tested here
//! without building a window.

use std::collections::BTreeSet;

use quantick_control_host::authority::CAPABILITY_VERSION;
use quantick_control_wire::command::Invoke;
use quantick_control_wire::notify;
use rust_decimal::Decimal;
use serde_json::{Value, json};

/// The same bounded wait as the original harness: wait attempts 1..=120, then
/// capture honest missing-image coverage on attempt 121.
pub const CONTROL_EVIDENCE_HOOK_FRAMES: u32 = 120;

/// The launch scenarios still pending, one of each kind.
#[derive(Debug, Default)]
pub struct LaunchScenarios {
    pending_control_annotation: Option<String>,
    pending_control_notification: Option<String>,
    pending_control_evidence: Option<String>,
    pending_control_mark: Option<String>,
    /// Lifetime-wide screenshot wait count, never reset by request rearming.
    evidence_frames: u32,
}

/// What the launch hooks asked for, as read: `None` where a hook was unset.
#[derive(Debug, Default)]
pub struct LaunchRequests {
    pub annotation: Option<String>,
    pub notification: Option<String>,
    pub evidence: Option<String>,
    pub mark: Option<String>,
}

/// Control-only launch inputs, captured before the window is built: whether
/// the access panel opens, the scopes a launch grants, and the scenarios.
#[derive(Debug, Default)]
pub struct ControlLaunch {
    pub panel: bool,
    pub scopes: Option<String>,
    pub scenarios: LaunchScenarios,
}

impl ControlLaunch {
    /// Read the `QUANTICK_CONTROL_*` hooks through `lookup`: the process
    /// environment, or a test's. A blank hook is an unset one; a mark of `1`
    /// asks for a mark with no note.
    pub fn capture(mut lookup: impl FnMut(&str) -> Option<std::ffi::OsString>) -> Self {
        let mut value = |name| lookup(name).and_then(|raw| raw.into_string().ok());
        let panel = value("QUANTICK_CONTROL_PANEL").is_some_and(|raw| raw == "1");
        let scopes = value("QUANTICK_CONTROL_SCOPES");
        let mark = value("QUANTICK_CONTROL_MARK")
            .filter(|raw| !raw.trim().is_empty())
            .map(|raw| if raw == "1" { String::new() } else { raw });
        let evidence = value("QUANTICK_CONTROL_EVIDENCE").filter(|raw| !raw.trim().is_empty());
        let annotation = value("QUANTICK_CONTROL_ANNOTATE").filter(|raw| !raw.trim().is_empty());
        let notification = value("QUANTICK_CONTROL_NOTIFY").filter(|raw| !raw.trim().is_empty());
        Self {
            panel,
            scopes,
            scenarios: LaunchScenarios::new(LaunchRequests {
                annotation,
                notification,
                evidence,
                mark,
            }),
        }
    }
}

/// One evidence capture being prepared: the scopes it reads and whether it
/// still wants the screenshot the grant allows.
#[derive(Debug)]
pub struct EvidenceCapture {
    request: String,
    pub scopes: BTreeSet<String>,
    pub wants_screenshot: bool,
    pub screenshot_not_granted: bool,
}

/// What an evidence capture does this frame.
#[derive(Debug)]
pub enum EvidenceStep {
    /// The screenshot has not arrived yet and the wait budget is not spent.
    Waiting,
    /// Capture now, labelling a screenshot that never came as timed out.
    Capture {
        scopes: BTreeSet<String>,
        screenshot: bool,
        image_timed_out: bool,
    },
}

/// What a captured evidence manifest covered, counted for the capture log.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct EvidenceSummary {
    pub evidence_id: String,
    pub content_digest: String,
    pub encoded_bytes: String,
    pub chunk_count: u64,
    pub captured_scopes: usize,
    pub omitted_scopes: usize,
    pub not_captured: usize,
    pub unavailable_fields: usize,
    pub screenshot: bool,
}

impl EvidenceSummary {
    /// Read `evidence.capture`'s manifest; a field it lacks counts as empty.
    #[must_use]
    pub fn from_manifest(manifest: &Value) -> Self {
        let text = |key: &str| manifest[key].as_str().unwrap_or_default().to_owned();
        let count = |value: &Value| value.as_array().map_or(0, Vec::len);
        let coverage = &manifest["coverage"];
        Self {
            evidence_id: text("evidence_id"),
            content_digest: text("content_digest"),
            encoded_bytes: text("encoded_bytes"),
            chunk_count: manifest["chunk_count"].as_u64().unwrap_or_default(),
            captured_scopes: count(&manifest["source_scopes"]),
            omitted_scopes: count(&coverage["omitted_scopes"]),
            not_captured: count(&coverage["not_captured"]),
            unavailable_fields: count(&coverage["unavailable_fields"]),
            screenshot: !manifest["screenshot"].is_null(),
        }
    }
}

/// A notification request resolved to the call that carries it, or refused
/// because it names no channel.
#[derive(Debug)]
pub enum NotificationStep {
    Ready(Invoke),
    Refused { channel: String },
}

/// Test support, published on purpose: what is still pending, read by the
/// application's launch tests to assert a hook was consumed exactly once.
#[derive(Debug, PartialEq, Eq)]
pub struct PendingScenarios<'a> {
    pub mark: Option<&'a str>,
    pub annotation: Option<&'a str>,
    pub notification: Option<&'a str>,
    pub evidence: Option<&'a str>,
}

impl LaunchScenarios {
    /// The scenarios the launch hooks asked for.
    #[must_use]
    pub fn new(requests: LaunchRequests) -> Self {
        Self {
            pending_control_annotation: requests.annotation,
            pending_control_notification: requests.notification,
            pending_control_evidence: requests.evidence,
            pending_control_mark: requests.mark,
            evidence_frames: 0,
        }
    }

    pub fn take_mark(&mut self) -> Option<String> {
        self.pending_control_mark.take()
    }

    #[must_use]
    pub fn has_annotation(&self) -> bool {
        self.pending_control_annotation.is_some()
    }

    #[must_use]
    pub fn has_evidence(&self) -> bool {
        self.pending_control_evidence.is_some()
    }

    /// The annotation's call once the chart has an anchor to hang it on —
    /// the newest bar's open time and close; until then the text stays
    /// pending. The close goes on the wire through
    /// [`crate::wire::canonical_decimal`], never through `f64`.
    pub fn annotation_at(&mut self, anchor: Option<(i64, Decimal)>) -> Option<Invoke> {
        let (time_unix_ms, close) = anchor?;
        let text = self.pending_control_annotation.take()?;
        let price = quantick_control::wire::canonical_decimal(close);
        let anchor = json!({ "time_unix_ms": time_unix_ms, "price": price });
        Some(Invoke {
            id: "annotate.label.create",
            version: CAPABILITY_VERSION,
            input: json!({ "anchors": [anchor], "text": text }),
        })
    }

    /// `channel:message`, or a bare message for the toast.
    pub fn notification(&mut self) -> Option<NotificationStep> {
        let request = self.pending_control_notification.take()?;
        let (channel, message) = request
            .split_once(':')
            .unwrap_or(("toast", request.as_str()));
        let id = match channel.trim() {
            "popup" => notify::POPUP_CAPABILITY_ID,
            "sound" => notify::SOUND_CAPABILITY_ID,
            "toast" => notify::TOAST_CAPABILITY_ID,
            other => {
                return Some(NotificationStep::Refused {
                    channel: other.to_owned(),
                });
            }
        };
        Some(NotificationStep::Ready(Invoke {
            id,
            version: CAPABILITY_VERSION,
            input: json!({ "message": message, "title": "From your assistant" }),
        }))
    }

    /// Take the pending evidence request and expand it against the grants in
    /// force now: `readable_scopes` is asked only when the request says `all`
    /// or names nothing, and a screenshot the grant withholds is dropped and
    /// reported rather than waited for.
    pub fn prepare_evidence(
        &mut self,
        readable_scopes: impl Fn() -> Vec<String>,
        grants_screenshot: bool,
    ) -> Option<EvidenceCapture> {
        let request = self.pending_control_evidence.take()?;
        let mut wants_screenshot = false;
        let mut scopes = BTreeSet::new();
        for token in request
            .split(',')
            .map(str::trim)
            .filter(|token| !token.is_empty())
        {
            match token {
                "screenshot" => wants_screenshot = true,
                "all" | "1" => scopes.extend(readable_scopes()),
                scope => {
                    scopes.insert(scope.to_owned());
                }
            }
        }
        if scopes.is_empty() {
            scopes.extend(readable_scopes());
        }
        let screenshot_not_granted = wants_screenshot && !grants_screenshot;
        wants_screenshot &= !screenshot_not_granted;
        Some(EvidenceCapture {
            request,
            scopes,
            wants_screenshot,
            screenshot_not_granted,
        })
    }

    /// Capture, or wait one more frame for the screenshot while the budget
    /// lasts; the request is re-armed when it waits.
    pub fn finish_evidence(
        &mut self,
        capture: EvidenceCapture,
        has_screenshot: bool,
    ) -> EvidenceStep {
        let missing = capture.wants_screenshot && !has_screenshot;
        if missing && self.evidence_frame_waited() {
            self.pending_control_evidence = Some(capture.request);
            return EvidenceStep::Waiting;
        }
        EvidenceStep::Capture {
            scopes: capture.scopes,
            screenshot: capture.wants_screenshot,
            image_timed_out: missing,
        }
    }

    /// Spend one frame of the lifetime wait budget; `false` once it is gone.
    pub fn evidence_frame_waited(&mut self) -> bool {
        self.evidence_frames = self.evidence_frames.saturating_add(1);
        self.evidence_frames <= CONTROL_EVIDENCE_HOOK_FRAMES
    }

    /// Test support: how many frames the evidence capture has waited.
    #[must_use]
    pub fn evidence_frames(&self) -> u32 {
        self.evidence_frames
    }

    /// Test support: what is still pending.
    #[must_use]
    pub fn pending(&self) -> PendingScenarios<'_> {
        PendingScenarios {
            mark: self.pending_control_mark.as_deref(),
            annotation: self.pending_control_annotation.as_deref(),
            notification: self.pending_control_notification.as_deref(),
            evidence: self.pending_control_evidence.as_deref(),
        }
    }

    /// Test support: queue an annotation as the hook would have.
    pub fn queue_annotation(&mut self, text: String) {
        self.pending_control_annotation = Some(text);
    }

    /// Test support: queue a notification as the hook would have.
    pub fn queue_notification(&mut self, request: String) {
        self.pending_control_notification = Some(request);
    }

    /// Test support: queue a mark as the hook would have.
    pub fn queue_mark(&mut self, note: String) {
        self.pending_control_mark = Some(note);
    }

    /// Test support: queue an evidence capture as the hook would have.
    pub fn queue_evidence(&mut self, request: String) {
        self.pending_control_evidence = Some(request);
    }
}

quantick_feed::hooks::declare_hooks![
    /// `=<text>`: one **agent-authored label** placed on the first frame at the newest bar, through
    /// `annotate.label.create` with an agent actor — the object every attribution surface is
    /// photographed from: the "assistant" chip in the object manager row, the `Placed by …` line in
    /// the inspector, the robot chip on the context bar, and the "Remove N object(s) placed for
    /// you" button the sweep gesture lives on. Pair with `QUANTICK_DRAWINGS_MANAGER=1` for the
    /// list, or select the object for the context bar
    "QUANTICK_CONTROL_ANNOTATE",
    /// `=<all|1|scope,…>[,screenshot]`: one **evidence bundle** captured on the first frame through
    /// `evidence.capture` — the very read a connected client calls, via
    /// `ControlAccess::invoke_local_read`, so a hooked run and a client run exercise one door.
    /// `all` (or `1`) means every registered snapshot scope the configured grant already reaches,
    /// taken from the registry rather than a list in the hook; anything else is a scope ID; adding
    /// `screenshot` asks for the window to be rasterised as well, which needs `observe.screenshot`
    /// in `QUANTICK_CONTROL_SCOPES` and raises the **screenshot notice** in the acknowledgement
    /// lane (the visible indicator threat-model O-18 requires, and the surface a capture run
    /// photographs). A capture that asked for an image waits up to `CONTROL_EVIDENCE_HOOK_FRAMES`
    /// (~2 s) for the window to present, then captures without one and says so in its coverage. The
    /// manifest goes to the log as `CONTROL_EVIDENCE_CAPTURED` with the evidence ID, content
    /// digest, byte and chunk counts, and how many scopes were captured, omitted, not captured and
    /// unavailable — which is what a scripted validation run asserts on. Nothing is written to disk
    "QUANTICK_CONTROL_EVIDENCE",
    /// `=<1|note>`: a **mark** taken on the first frame through the hotkey's own action
    /// (`attention.mark.create`, Ctrl+M in the app): the journal gets an `attention.mark.created`
    /// event carrying the resolved cursor target — on a first headless frame the pointer is over
    /// nothing, so the target reports unavailability honestly — plus the note (`1` = no note). Pair
    /// with `QUANTICK_CONTROL_ACCESS=1` and an `events.read` / `quantick_read_events` client to
    /// photograph the event; during a replay the mark is also appended to the recording's control
    /// trace sidecar (`<session>.control-trace.jsonl`) and re-injected on the next run of that
    /// recording
    "QUANTICK_CONTROL_MARK",
    /// `=<popup|toast|sound>:<message>`: one **notification** raised on the first frame through
    /// `notify.*` with an agent actor: `popup` opens the assistant's window over the chart (title,
    /// message, `Sent by …`, Dismiss), `toast` posts to the acknowledgement lane, `sound` asks the
    /// platform for its alert (and reports honestly when the build has no audio backend). The rate
    /// limit applies to the hook exactly as to a client, so a third call in a burst is refused
    "QUANTICK_CONTROL_NOTIFY",
    /// `=1`: the **Local agent access** window open at launch — status, the read-scope checkboxes
    /// for the next connection, the enable/disable button, the connected-clients list with
    /// per-client revoke, and the last UI-drain/capture budget line. Otherwise opened from
    /// `window menu > Settings > Manage clients…` (or the title strip's agent pill once enabled),
    /// which a scripted run cannot press. Sends the access panel's own `Intent::Open`
    "QUANTICK_CONTROL_PANEL",
    /// `=<ids>`: which scopes the next connection is granted, by ID — the panel's own checkboxes
    /// without a hand on the mouse, through the same `configure_scopes` call they write.
    /// `all-reads` is the safe default grant, `analyst-tier` the private reads (paper account, user
    /// text, diagnostic logs, evidence, screenshots), `annotate-tier` the whole annotate tier
    /// (chart objects, notifications, sound, scripts), and any comma-separated list of registered
    /// permission IDs is honoured (`all-reads,annotate,annotate.chart`). An unregistered ID is
    /// refused with a `CONTROL_SCOPE_HOOK_REFUSED` log rather than silently dropped. Pair with
    /// `QUANTICK_CONTROL_ACCESS=1`: the profile follows the scopes, so a grant with any private
    /// read raises the ceiling to `analyst` and a grant with any annotate scope to `annotator`, and
    /// the panel's status line says which
    "QUANTICK_CONTROL_SCOPES"
];

#[cfg(test)]
#[path = "launch_tests.rs"]
mod tests;
