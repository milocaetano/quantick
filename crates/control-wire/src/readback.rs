//! The shape of a readback row, and the two reads a row can name.
//!
//! A family module declares its own rows beside the capabilities they
//! reconcile, and `crate::retry_matrix` joins them. The row type lives here
//! rather than there so a family does not import the matrix that imports it:
//! `crates/guards/src/cycle.rs` states why a module cycle is worth one small
//! module.

use quantick_control::registry::IdempotencyPolicy;
use quantick_control_host::authority::SNAPSHOT_CAPABILITY_ID;
use quantick_control_host::events::READ_CAPABILITY_ID as EVENTS_READ_CAPABILITY_ID;

/// Why a sample cannot be filled.
#[derive(Debug)]
pub enum FillError {
    /// A `{name}` outside [`PLACEHOLDERS`].
    UnknownPlaceholder(String),
    /// The filled text is not JSON.
    NotJson {
        input: String,
        source: serde_json::Error,
    },
}

impl std::fmt::Display for FillError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownPlaceholder(name) => write!(
                f,
                "`{name}` is not a sample placeholder; use one of {PLACEHOLDERS:?}"
            ),
            Self::NotJson { input, source } => write!(f, "`{input}` is not JSON: {source}"),
        }
    }
}

impl std::error::Error for FillError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::UnknownPlaceholder(_) => None,
            Self::NotJson { source, .. } => Some(source),
        }
    }
}

/// The grant test proving no grant hands out the ceiling a trade-tier
/// capability needs: the proof every `trade.*` row and
/// `strategy.script.action.set` cite, here because both a handler family and
/// a wire family name it.
pub const TRADE_UNREACHABLE_TEST: &str = "no_grant_hands_out_a_ceiling_outside_the_grantable_list";

/// One mutable capability, and how a client reconciles a call to it whose
/// answer it never saw. Only some owe a row
/// (`quantick_control_handlers::retry_matrix::needs_row`).
#[derive(Clone, Copy, Debug)]
pub struct Readback {
    /// The capability this row covers.
    pub capability: &'static str,
    /// The policy the descriptor is expected to publish. Not a second source
    /// of truth — the matrix renders the descriptor's own — but the tripwire:
    /// a descriptor whose policy moves without this row being revisited is
    /// `quantick_control_handlers::retry_matrix::Drift::PolicyMoved`, because the readback that suited a retryable
    /// call rarely suits one that is not.
    pub policy: IdempotencyPolicy,
    /// The read capability that shows the effect.
    pub read: &'static str,
    /// The `snapshot.read` scope, when `read` is `snapshot.read`.
    pub scope: Option<&'static str>,
    /// The journal event kind, when `read` is `events.read`.
    pub event: Option<&'static str>,
    /// The field that shows the effect: a dotted path, `[]` stepping into an
    /// array; a call that sets several names each path, `, ` between them.
    /// Inside the scope's value for a snapshot, inside each event of `event`'s
    /// kind for the journal.
    pub field: &'static str,
    /// What the field says when the call applied, against a reading taken
    /// before the call.
    pub applied_when: &'static str,
    /// The tests that exercise this row: transport tests through the real
    /// local gateway, a `control-handlers` test through a fake host, or a
    /// test in the crate that owns the rule the row relies on.
    pub proven_by: &'static [&'static str],
    /// How [`EVERY_OPTIONAL_TEST`] replays this row's call with its answer
    /// dropped. A `forbidden` row's sample is sent by no test: the drift
    /// guard checks it against the input schema. Not rendered: it is the
    /// transport suite's input, kept on the row so a new call docks its
    /// sample here and touches no app test.
    pub replay: Option<Replay>,
}

impl Readback {
    /// Each path [`Self::field`] names, in order.
    pub fn paths(&self) -> impl Iterator<Item = &'static str> {
        self.field.split(", ")
    }

    /// This row, replayed by sending `input` at `version`.
    pub const fn replays(self, version: u32, expect: Expect, input: &'static str) -> Self {
        Readback {
            replay: Some(Replay::Sample {
                version,
                expect,
                input,
            }),
            ..self
        }
    }

    /// This row, replayed from live window state by the app harness's
    /// `STATEFUL` list.
    pub const fn replays_stateful(self) -> Self {
        Readback {
            replay: Some(Replay::Stateful),
            ..self
        }
    }
}

/// How the transport suite builds a row's call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Replay {
    /// `input` is JSON text sent as written once its placeholders are filled:
    /// [`PLACEHOLDERS`] and nothing else. A `forbidden` row's sample is sent
    /// once, keyed, to be refused before the application: it `Stays`.
    Sample {
        version: u32,
        expect: Expect,
        input: &'static str,
    },
    /// The payload needs live window state (a placed drawing, an applied
    /// theme, a slot id) or a predecessor call, so the app harness builds it.
    Stateful,
}

/// What a row's readback must do across its call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Expect {
    /// The call acts and answers `Success`: the field reads differently
    /// afterwards.
    Moves,
    /// The call is refused, or acts on nothing: the field reads the same
    /// afterwards.
    Stays,
}

/// The facts a sample may name, each standing for one JSON value: the
/// active tab's id, its flow pane's id, two anchors on its two newest bars,
/// the newer one alone, those two as chart anchors, the chart pair and a
/// corner at the newer bar and the older price, the older and that corner,
/// and the tab's feed id.
pub const PLACEHOLDERS: [&str; 8] = [
    "{tab_id}",
    "{pane_id}",
    "{anchors}",
    "{anchor}",
    "{chart_anchors}",
    "{chart_corners}",
    "{level_anchors}",
    "{feed_id}",
];

/// The values [`PLACEHOLDERS`] stand for, as JSON.
#[derive(Clone, Debug)]
pub struct SampleFacts {
    pub tab_id: serde_json::Value,
    pub pane_id: serde_json::Value,
    pub anchors: serde_json::Value,
    pub anchor: serde_json::Value,
    pub chart_anchors: serde_json::Value,
    /// Three chart anchors no line holds: a triangle or a channel.
    pub chart_corners: serde_json::Value,
    /// Two chart anchors at one price: one horizontal level.
    pub level_anchors: serde_json::Value,
    pub feed_id: serde_json::Value,
}

impl SampleFacts {
    /// `input` with each placeholder replaced by its fact, parsed. Refuses a
    /// placeholder outside [`PLACEHOLDERS`]: a `{` opening a name rather than
    /// a JSON object.
    pub fn fill(&self, input: &str) -> Result<serde_json::Value, FillError> {
        let facts = [
            &self.tab_id,
            &self.pane_id,
            &self.anchors,
            &self.anchor,
            &self.chart_anchors,
            &self.chart_corners,
            &self.level_anchors,
            &self.feed_id,
        ];
        let mut text = String::with_capacity(input.len());
        let mut rest = input;
        while let Some(open) = rest.find('{') {
            text.push_str(&rest[..open]);
            rest = &rest[open..];
            let names_something = rest[1..]
                .chars()
                .next()
                .is_some_and(|next| next.is_ascii_alphabetic() || next == '_');
            if !names_something {
                text.push('{');
                rest = &rest[1..];
                continue;
            }
            let Some(index) = PLACEHOLDERS.iter().position(|name| rest.starts_with(name)) else {
                let end = rest.find('}').map_or(rest.len(), |close| close + 1);
                return Err(FillError::UnknownPlaceholder(rest[..end].to_owned()));
            };
            text.push_str(&facts[index].to_string());
            rest = &rest[PLACEHOLDERS[index].len()..];
        }
        text.push_str(rest);
        serde_json::from_str(&text).map_err(|source| FillError::NotJson {
            input: input.to_owned(),
            source,
        })
    }
}

/// Every reachable `optional` row, one keyed call and its retry each.
pub const EVERY_OPTIONAL_TEST: &str =
    "every_reachable_optional_row_replays_a_dropped_answer_and_begins_once";

/// The registry test that a `forbidden` policy refuses every key; the drift
/// guard holds each row's policy to its descriptor's.
pub const EVERY_FORBIDDEN_TEST: &str = "check_idempotency_key_states_the_whole_policy";

pub const UNKNOWN_OUTCOME_TEST: &str =
    "a_keyed_action_held_past_its_deadline_is_refused_as_unknown_and_reconciled_by_readback";

/// A row read back through one `snapshot.read` scope.
pub const fn snapshot(
    capability: &'static str,
    policy: IdempotencyPolicy,
    scope: &'static str,
    field: &'static str,
    applied_when: &'static str,
    proven_by: &'static [&'static str],
) -> Readback {
    Readback {
        capability,
        policy,
        read: SNAPSHOT_CAPABILITY_ID,
        scope: Some(scope),
        event: None,
        field,
        applied_when,
        proven_by,
        replay: None,
    }
}

/// A row read back through the journal, from a cursor taken before the call.
pub const fn journal(
    capability: &'static str,
    policy: IdempotencyPolicy,
    event: &'static str,
    field: &'static str,
    applied_when: &'static str,
    proven_by: &'static [&'static str],
) -> Readback {
    Readback {
        capability,
        policy,
        read: EVENTS_READ_CAPABILITY_ID,
        scope: None,
        event: Some(event),
        field,
        applied_when,
        proven_by,
        replay: None,
    }
}

/// How many rows the declared families hold between them.
pub const fn total(families: &[&[Readback]]) -> usize {
    let mut counted = 0;
    let mut family = 0;
    while family < families.len() {
        counted += families[family].len();
        family += 1;
    }
    counted
}

/// The declared families as one table, at compile time: the joined array is
/// `const` data, exactly as the single written array was.
///
/// The seed row is the first family's first, so a family declared empty and
/// listed first fails compilation rather than silently shortening the table.
pub const fn flatten<const N: usize>(families: &[&[Readback]]) -> [Readback; N] {
    assert!(
        N == total(families),
        "the joined table is as long as the declared families, and no longer"
    );
    let mut joined = [families[0][0]; N];
    let mut next = 0;
    let mut family = 0;
    while family < families.len() {
        let rows = families[family];
        let mut row = 0;
        while row < rows.len() {
            joined[next] = rows[row];
            next += 1;
            row += 1;
        }
        family += 1;
    }
    joined
}
