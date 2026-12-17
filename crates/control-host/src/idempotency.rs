//! Deduplication for the keys the capability descriptors already promise.
//!
//! Eleven `layout.*` capabilities, `feed.reconnect`, `feed.reload` and the
//! `trade.*` shaping family declare [`IdempotencyPolicy::Optional`], and say
//! why in prose: "Applying the same arrangement twice leaves the same
//! arrangement, so a client may retry a dropped call without wondering what
//! the first one did." Until this module existed the gateway refused every
//! one of those keys before dispatch, so a client that read the descriptor
//! and did the correct thing got `control.invalid_request` for its trouble.
//!
//! The shape is the reference host's — `quantick_control::fake` has carried
//! it since the contract was written — with the differences a real gateway
//! forces:
//!
//! - **A retryable failure is never recorded.** The reference host has no
//!   backpressure or timeout paths; this one does. Recording a `BACKPRESSURE`
//!   outcome under a key would pin the client to that failure for the whole
//!   retention window, which inverts the guarantee the key exists for. Only a
//!   success or a non-retryable failure is terminal enough to replay.
//! - **An oversized result retains a bounded uncertainty refusal.** The
//!   reference host can roll its effect back; a gateway cannot un-move a pane.
//!   The original response still goes out, but a keyed retry gets a
//!   non-retryable readback instruction instead of executing again.
//!
//! Three limits are worth stating plainly rather than leaving to be
//! discovered.
//!
//! **The guarantee is per connection, not per client.** `principal_id` is
//! minted from `random_bytes` when a connection completes its handshake, so a
//! client that reconnects arrives as a different principal and its keys
//! re-execute. That is the narrower half of what the descriptor prose
//! promises, and it is deliberate: the only identifiers that do survive a
//! reconnect are the bearer token, which every client of one grant shares,
//! and the handshake's `client_name`, which the client supplies and nothing
//! authenticates. Scoping by either would let one client replay another's
//! recorded result, so the guarantee stops where authenticated identity
//! stops. Widening it needs a durable client identity the handshake proves,
//! which is a contract change and not this module's to make.
//!
//! **Retention is bounded, and so is the wait behind it.** The guarantee
//! covers the most recent [`CONTROL_IDEMPOTENCY_MAX_ENTRIES`] keys within
//! [`CONTROL_IDEMPOTENCY_RETENTION_MS`].
//!
//! The wait is the subtler half. A `control.timeout` says the response thread
//! stopped waiting, not that the action did not happen. Cancellation and
//! application dispatch arbitrate one atomic transition. If dispatch won,
//! the timeout is non-retryable even with a key: a bounded record can expire
//! or be evicted before a future retry. The initial timeout is not the final
//! outcome, so the thread keeps the reservation and follows
//! the call for one more request window, records what actually happened
//! without sending it, and the retry replays that.
//!
//! That follow-on wait is bounded, and what happens when the bound is reached
//! is the part worth getting right. Two obvious answers are both wrong. Wait
//! forever and a wedged application accumulates parked threads, socket writer
//! clones and reservations that nothing caps — and the client is told to retry
//! a key that will answer `control.request_in_progress` for as long as the
//! wedge lasts. Free the key instead and an action merely *slow* (a
//! `feed.reload` rebuilding a chart) has its retry run it a second time, which
//! is the one outcome this module exists to prevent.
//!
//! Which slots the waiting thread keeps is part of the same question. The
//! request ID and the gateway-wide buffered-response slot go back as soon as
//! the answer is sent: they are shared across connections, and holding either
//! through the wait would refuse another client's request while nothing is
//! running. The connection's own in-flight slot is held until the wait ends,
//! because that one is what bounds how many response threads a single client
//! can have alive — and a wedged application is exactly when that bound has
//! to hold.
//!
//! So the bound records rather than releases. When the window closes with no
//! answer, the outcome genuinely is unknown, and that is what goes in the
//! store: a non-retryable refusal naming the uncertainty, with a next step
//! saying to read the state back. A retry then gets a stable answer instead of
//! either a second execution or an indefinite hold, and reconciling by
//! readback is exactly the contract a call whose outcome cannot be determined
//! is allowed to offer.
//!
//! **A replayed answer is not marked as one on the wire.** The `warnings`
//! field that would carry such a mark has no producer anywhere in the tree,
//! and inventing its first code here would add to the published contract
//! rather than honour it.
//!
//! The store is owned by the connection authority, so it lives exactly as
//! long as one enabling of the gateway. Disabling and re-enabling access
//! mints a new token and a new descriptor; records from the old grant have no
//! business surviving into the new one.
//!
//! [`IdempotencyPolicy::Optional`]: quantick_control::registry::IdempotencyPolicy::Optional

use quantick_control::id::static_id;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, MutexGuard},
};

use quantick_control::{
    canonical::{Sha256Digest, canonical_sha256},
    envelope::{RequestEnvelope, ResponseEnvelope, ResponseOutcome},
    error::{ControlError, codes},
    id::{CapabilityId, ErrorCode, IdempotencyKey, InstanceId, PrincipalId},
    limits::{
        CONTROL_IDEMPOTENCY_MAX_ENTRIES, CONTROL_IDEMPOTENCY_RECORD_MAX_BYTES,
        CONTROL_IDEMPOTENCY_RETENTION_MS,
    },
    wire::ModuleRevision,
};
use serde_json::json;

/// What makes two calls the same call.
///
/// `principal_id` is in the key and not merely alongside it: a record belongs
/// to the client that made it, so a second connection presenting the same key
/// gets its own execution rather than a stranger's recorded result. That is
/// the reference host's scope, kept here because the consequence of widening
/// it is a client reading another client's answer.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct IdempotencyScope {
    instance_id: InstanceId,
    principal_id: PrincipalId,
    capability_id: CapabilityId,
    capability_version: u32,
    key: IdempotencyKey,
}

#[derive(Clone, Debug)]
struct IdempotencyRecord {
    input_digest: Sha256Digest,
    outcome: ResponseOutcome,
    module_revisions: Vec<ModuleRevision>,
    /// When the record was written, on the caller's clock. Retention is
    /// measured against this rather than read from a clock inside the store,
    /// so the store itself stays testable without one.
    stored_at_unix_ms: i64,
}

/// One request's place in the store, computed before dispatch and spent
/// after it.
#[derive(Clone, Debug)]
pub struct IdempotencyTicket {
    scope: IdempotencyScope,
    input_digest: Sha256Digest,
    /// Held from the moment [`IdempotencyStore::admit`] lets this call
    /// through until the last clone of the ticket is dropped. The response
    /// thread's clone outlives the connection loop's, so the release happens
    /// after the record is written and never before it.
    reservation: Option<Arc<ScopeReservation>>,
}

/// One scope, held for as long as its dispatch is in flight.
///
/// Without this the guarantee has a hole exactly where it is needed most. A
/// record is written when the response is produced, and an action's response
/// is produced on a worker thread after the connection loop has gone back to
/// reading. A client that pipelines its retry — sends the second call
/// *because* the first has not answered, which is the case the descriptors
/// name — would find no record yet and act twice.
///
/// Releasing on drop is what makes every exit correct without every exit
/// having to know: the two paths that record, and the refusals that
/// dispatched nothing and must leave the key free for the retry they invite.
#[derive(Debug)]
struct ScopeReservation {
    scope: IdempotencyScope,
    store: Arc<IdempotencyStore>,
}

impl Drop for ScopeReservation {
    fn drop(&mut self) {
        self.store.release(&self.scope);
    }
}

/// Records and reservations under one lock, because "has this been answered"
/// and "is this being answered" are one question and must not be asked in two
/// steps a competing call can slip between.
#[derive(Debug, Default)]
struct Ledger {
    records: BTreeMap<IdempotencyScope, IdempotencyRecord>,
    /// The digest travels with the reservation so a key reused over different
    /// input is a conflict while the first call is still running, exactly as
    /// it is once the first call has finished. Telling such a caller to retry
    /// would be sending it back for an answer it can never get.
    in_flight: BTreeMap<IdempotencyScope, Sha256Digest>,
}

/// The records one enabling of the gateway retains.
#[derive(Debug, Default)]
pub struct IdempotencyStore {
    ledger: Mutex<Ledger>,
}

impl IdempotencyStore {
    /// The ledger, or nothing when a panic left it unreadable.
    ///
    /// A poisoned lock means the store's own history is unknown, and this
    /// repository's rule for that is the safe side rather than the convenient
    /// one — `ConnectionSlots::is_in_flight` reads a poisoned lock as "in
    /// flight" for exactly this reason. Here the safe side is to admit
    /// nothing: a keyed call whose history cannot be read might already have
    /// run, and letting it through is the double effect the key exists to
    /// prevent. Calls carrying no key never reach this lock and are untouched.
    fn ledger(&self) -> Option<MutexGuard<'_, Ledger>> {
        self.ledger.lock().ok()
    }

    /// The ticket for `envelope`, or `None` when the request carries no key.
    ///
    /// Called only after the host's contract has accepted the request through
    /// [`admit_payload`], which is what makes a present key proof that the
    /// descriptor allows one: it refuses a key on a `Forbidden` capability before
    /// this is ever reached.
    ///
    /// [`admit_payload`]: crate::admission::CapabilityAdmitted::admit_payload
    pub fn ticket(
        instance_id: &InstanceId,
        principal_id: &PrincipalId,
        envelope: &RequestEnvelope,
    ) -> Result<Option<IdempotencyTicket>, ControlError> {
        let Some(key) = envelope.idempotency_key.clone() else {
            return Ok(None);
        };
        // A dry run mutates nothing, so there is nothing for a key to
        // deduplicate and it reserves none — the contract says so in §5.2 and
        // the reference host does the same. Unreachable while `prepare`
        // refuses every dry run, and stated here rather than left to the
        // digest, which could only ever tell two dry runs apart.
        if envelope.dry_run {
            return Ok(None);
        }
        // `expected_revisions` cannot be non-empty on this host — `prepare`
        // refuses an envelope carrying any — but it is digested anyway, so a
        // later host that starts accepting them cannot forget that two calls
        // differing only there are different calls.
        let mut expected_revisions = envelope.expected_revisions.clone();
        expected_revisions.sort_by(|left, right| left.module_id.cmp(&right.module_id));
        let digest_input = json!({
            "expected_revisions": expected_revisions,
            "payload": envelope.payload,
        });
        let input_digest = canonical_sha256(&digest_input)
            .map_err(|error| ControlError::invalid_request(error.to_string()))?;
        Ok(Some(IdempotencyTicket {
            reservation: None,
            scope: IdempotencyScope {
                instance_id: instance_id.clone(),
                principal_id: principal_id.clone(),
                capability_id: envelope.capability_id.clone(),
                capability_version: envelope.capability_version,
                key,
            },
            input_digest,
        }))
    }

    /// Answer this request from the store, refuse it, or reserve its key and
    /// let it through.
    ///
    /// `Some(response)` is the whole answer and the call never reaches the
    /// application: a replay of the recorded outcome, a conflict, or the
    /// refusal a caller gets for racing its own retry. `None` means the call
    /// proceeds, and `ticket` now holds the reservation that keeps a second
    /// one out until this has finished.
    ///
    /// Expiry runs first, so a key that aged out re-executes instead of
    /// replaying a stale outcome: a retry that arrives a day late is not the
    /// retry the guarantee exists for.
    pub fn admit(
        store: &Arc<Self>,
        ticket: &mut IdempotencyTicket,
        envelope: &RequestEnvelope,
        now_unix_ms: i64,
    ) -> Option<ResponseEnvelope> {
        let Some(mut ledger) = store.ledger() else {
            return Some(rebuild(
                envelope,
                Vec::new(),
                ResponseOutcome::Failure {
                    error: ControlError::new(
                        static_id(ErrorCode::new(codes::CAPABILITY_UNAVAILABLE)),
                        "this instance cannot account for idempotency keys",
                        false,
                    ),
                },
            ));
        };
        expire(&mut ledger.records, now_unix_ms);
        if let Some(record) = ledger.records.get(&ticket.scope) {
            if record.input_digest != ticket.input_digest {
                return Some(rebuild(
                    envelope,
                    Vec::new(),
                    ResponseOutcome::Failure {
                        error: ControlError::idempotency_conflict(),
                    },
                ));
            }
            return Some(rebuild(
                envelope,
                record.module_revisions.clone(),
                record.outcome.clone(),
            ));
        }
        if let Some(running) = ledger.in_flight.get(&ticket.scope) {
            let error = if running == &ticket.input_digest {
                // A reservation protects this call now, but capacity eviction
                // can remove its terminal result before a later retry arrives.
                ControlError::outcome_unknown(codes::REQUEST_IN_PROGRESS)
            } else {
                ControlError::idempotency_conflict()
            };
            return Some(rebuild(
                envelope,
                Vec::new(),
                ResponseOutcome::Failure { error },
            ));
        }
        ledger
            .in_flight
            .insert(ticket.scope.clone(), ticket.input_digest.clone());
        drop(ledger);
        ticket.reservation = Some(Arc::new(ScopeReservation {
            scope: ticket.scope.clone(),
            store: Arc::clone(store),
        }));
        None
    }

    /// Drop everything a principal owns, because the connection it was
    /// minted for has gone.
    ///
    /// `principal_id` lives for one handshake, so a closed connection's
    /// records can never be replayed by anyone — but they would still hold
    /// entries against the cap for the whole retention window, and a client
    /// that reconnects a few times would evict the records of the connections
    /// still running. Releasing them at the door keeps the cap meaning what
    /// it says.
    pub fn forget_principal(&self, principal_id: &PrincipalId) {
        let Some(mut ledger) = self.ledger() else {
            return;
        };
        ledger
            .records
            .retain(|scope, _| &scope.principal_id != principal_id);
        ledger
            .in_flight
            .retain(|scope, _| &scope.principal_id != principal_id);
    }

    fn release(&self, scope: &IdempotencyScope) {
        if let Some(mut ledger) = self.ledger() {
            ledger.in_flight.remove(scope);
        }
    }

    /// Close out a keyed call whose client already gave up waiting.
    ///
    /// Three endings, and telling them apart is the point. `settled` present
    /// is the real answer arriving late: record it, and the retry replays it.
    /// Absent while the call may have acted — the application got past every
    /// pre-dispatch refusal — is the one nobody can determine, and it records
    /// as such so the retry gets a stable refusal instead of a second
    /// execution. Absent while it cannot have acted is simply nothing
    /// happening: the key is released with the ticket and the retry is free to
    /// try again, which is what a caller whose call never ran is owed.
    pub fn settle(
        &self,
        ticket: &IdempotencyTicket,
        envelope: &RequestEnvelope,
        settled: Option<&ResponseEnvelope>,
        may_have_acted: bool,
        now_unix_ms: i64,
    ) {
        match settled {
            Some(response) => self.record(ticket, response, now_unix_ms),
            None if may_have_acted => self.record_unresolved(ticket, envelope, now_unix_ms),
            None => {}
        }
    }

    /// Retain the fact that this call's outcome could not be determined.
    ///
    /// Reached when a keyed call timed out and the application had still not
    /// answered a full request window later. The refusal is non-retryable on
    /// purpose: the caller cannot get past it by asking again, and asking
    /// again is precisely what must not re-run the action.
    fn record_unresolved(
        &self,
        ticket: &IdempotencyTicket,
        envelope: &RequestEnvelope,
        now_unix_ms: i64,
    ) {
        let mut error = ControlError::new(
            static_id(ErrorCode::new(codes::TIMEOUT)),
            "the outcome of this call under this idempotency key is unknown",
            false,
        );
        error.context.next_steps = vec![
            "Read the state back to see whether the call took effect; retrying this key cannot."
                .to_owned(),
        ];
        let unresolved = rebuild(envelope, Vec::new(), ResponseOutcome::Failure { error });
        self.record(ticket, &unresolved, now_unix_ms);
    }

    /// Retain `response` as this ticket's answer, when it is one worth
    /// replaying.
    ///
    /// A retryable failure is deliberately dropped rather than stored; see
    /// the module documentation for why keeping it would be the opposite of
    /// the guarantee.
    pub fn record(
        &self,
        ticket: &IdempotencyTicket,
        response: &ResponseEnvelope,
        now_unix_ms: i64,
    ) {
        if !is_terminal(&response.outcome) {
            return;
        }
        let retained = (&response.outcome, &response.module_revisions);
        let retained_bytes = serde_json::to_vec(&retained)
            .map(|bytes| bytes.len())
            .unwrap_or(usize::MAX);
        // A large terminal answer still consumed the key. Losing the result
        // must not turn the next attempt into a second execution.
        let oversized = retained_bytes > CONTROL_IDEMPOTENCY_RECORD_MAX_BYTES;
        let Some(mut ledger) = self.ledger() else {
            return;
        };
        // The reservation is this record's licence to exist. `record` runs
        // while the ticket is alive, so in every ordinary path the scope is
        // still reserved — except one: a response worker is detached and
        // nobody joins it, so it can finish after its connection closed and
        // `forget_principal` swept. Writing then would leave a record no
        // client can ever reach, holding a slot against the cap that the
        // sweep exists to free.
        if !ledger.in_flight.contains_key(&ticket.scope) {
            return;
        }
        make_room(&mut ledger.records, &ticket.scope.principal_id);
        ledger.records.insert(
            ticket.scope.clone(),
            IdempotencyRecord {
                input_digest: ticket.input_digest.clone(),
                outcome: if oversized {
                    ResponseOutcome::Failure {
                        error: ControlError::outcome_unknown(codes::PAYLOAD_TOO_LARGE),
                    }
                } else {
                    response.outcome.clone()
                },
                module_revisions: if oversized {
                    Vec::new()
                } else {
                    response.module_revisions.clone()
                },
                stored_at_unix_ms: now_unix_ms,
            },
        );
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.ledger()
            .expect("the test store is readable")
            .records
            .len()
    }

    #[cfg(test)]
    fn in_flight(&self) -> usize {
        self.ledger()
            .expect("the test store is readable")
            .in_flight
            .len()
    }
}

/// The ticket this request proceeds under, or the answer it gets instead.
///
/// `Err` is a complete response and the call never reaches the application: a
/// replay of the recorded outcome, a conflict, or a refusal. `Ok(Some)`
/// proceeds holding its key until the ticket drops; `Ok(None)` is a request
/// that carried no key and is subject to none of this.
///
/// This lives here rather than in the connection loop so the gateway's trunk
/// carries a call to it and not a body — the rule the size ratchet enforces,
/// which caught this very change growing `server.rs` past its threshold.
///
/// The answer is boxed because a `ResponseEnvelope` is far larger than a
/// ticket, and the common return is the ticket; the repository boxes the big
/// side of a lopsided type elsewhere for the same reason
/// (`ControlError::context`, `UiRequest::actor`).
pub fn admitted(
    store: &Arc<IdempotencyStore>,
    instance_id: &InstanceId,
    principal_id: &PrincipalId,
    envelope: &RequestEnvelope,
    now_unix_ms: i64,
) -> Result<Option<IdempotencyTicket>, Box<ResponseEnvelope>> {
    let mut ticket = match IdempotencyStore::ticket(instance_id, principal_id, envelope) {
        Ok(ticket) => ticket,
        Err(error) => {
            return Err(Box::new(rebuild(
                envelope,
                Vec::new(),
                ResponseOutcome::Failure { error },
            )));
        }
    };
    if let Some(held) = ticket.as_mut()
        && let Some(answered) = IdempotencyStore::admit(store, held, envelope, now_unix_ms)
    {
        return Err(Box::new(answered));
    }
    Ok(ticket)
}

/// A success or a refusal the caller cannot get past by trying again.
///
/// A retryable error is the whole reason a client sent a key: replaying it
/// would turn one full queue into a full queue for the rest of the window.
fn is_terminal(outcome: &ResponseOutcome) -> bool {
    match outcome {
        ResponseOutcome::Success { .. } => true,
        ResponseOutcome::Failure { error } => !error.retryable,
    }
}

/// The recorded outcome, stamped for the request asking for it now.
///
/// The request ID, protocol version and instance come from the live envelope
/// rather than the record: a replay answers *this* request, and a client that
/// matched responses by the recorded ID would never see its reply.
/// `capture_revision` is `None` because no capture happened this time.
fn rebuild(
    envelope: &RequestEnvelope,
    module_revisions: Vec<ModuleRevision>,
    outcome: ResponseOutcome,
) -> ResponseEnvelope {
    ResponseEnvelope {
        protocol_version: envelope.protocol_version,
        request_id: envelope.request_id.clone(),
        instance_id: envelope.instance_id.clone(),
        capture_revision: None,
        module_revisions,
        outcome,
        warnings: Vec::new(),
    }
}

fn expire(records: &mut BTreeMap<IdempotencyScope, IdempotencyRecord>, now_unix_ms: i64) {
    records.retain(|_, record| {
        // A record stamped in the future reads as age zero rather than as
        // expired, so a clock that steps backwards cannot flush the store.
        let age_ms = now_unix_ms.saturating_sub(record.stored_at_unix_ms).max(0);
        u64::try_from(age_ms).unwrap_or(u64::MAX) < CONTROL_IDEMPOTENCY_RETENTION_MS
    });
}

/// Evict until one more record fits, taking from whichever principal holds
/// the most.
///
/// A busy session reaches the entry cap long before anything ages out, and
/// refusing every new key once full would never recover. Which record goes is
/// the part worth choosing: oldest-first across the whole store lets one
/// chatty connection spend the cap and silently withdraw the guarantee every
/// other connection was published. Taking from the largest holder — the
/// incoming principal itself when it is the largest, which is the common case
/// — limits that interference but does not eliminate it. A new principal can
/// still evict a larger holder's record before its TTL. Ties go to
/// the oldest record of that principal, so a holder still loses its stalest
/// key rather than an arbitrary one.
fn make_room(records: &mut BTreeMap<IdempotencyScope, IdempotencyRecord>, incoming: &PrincipalId) {
    while records.len() >= CONTROL_IDEMPOTENCY_MAX_ENTRIES {
        let mut held = BTreeMap::<&PrincipalId, usize>::new();
        for scope in records.keys() {
            *held.entry(&scope.principal_id).or_default() += 1;
        }
        // `max_by_key` keeps the last maximum, and the map is ordered, so the
        // tie-break is the highest principal id rather than an arbitrary one;
        // the incoming principal wins its own tie so a client cannot grow past
        // its share by racing another of the same size.
        let Some(fullest) = held
            .into_iter()
            .max_by_key(|(principal, count)| (*count, *principal == incoming, *principal))
            .map(|(principal, _)| principal.clone())
        else {
            break;
        };
        let Some(oldest) = records
            .iter()
            .filter(|(scope, _)| scope.principal_id == fullest)
            .min_by_key(|(scope, record)| (record.stored_at_unix_ms, *scope))
            .map(|(scope, _)| scope.clone())
        else {
            break;
        };
        records.remove(&oldest);
    }
}

#[cfg(test)]
#[path = "idempotency_tests.rs"]
mod idempotency_tests;
