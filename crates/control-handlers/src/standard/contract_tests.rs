//! The standard contract's tiers: what the observer ceiling reaches and which
//! revisions it admits.

use super::{Unreached, contract, standard_actions};
use crate::observer::{ANALYST_PROFILE_ID, OBSERVER_PROFILE_ID};
use quantick_control::envelope::RequestEnvelope;
use quantick_control::handshake::{CURRENT_PROTOCOL_VERSION, ProfileAuthority as _};
use quantick_control::id::{CapabilityId, InstanceId, RequestId};
use quantick_control::wire::{ModuleRevision, WireU64};
use quantick_control_host::authority::{module, profile};
use quantick_control_wire::attention::MARK_CAPABILITY_ID;
use serde_json::{Value, json};
use std::collections::BTreeSet;

fn request(capability: &str, payload: Value) -> RequestEnvelope {
    RequestEnvelope {
        protocol_version: CURRENT_PROTOCOL_VERSION,
        request_id: RequestId::new("contract-test").unwrap(),
        instance_id: InstanceId::from_bytes([1; 16]),
        capability_id: CapabilityId::new(capability).unwrap(),
        capability_version: 1,
        expected_revisions: Vec::new(),
        idempotency_key: None,
        dry_run: false,
        reason: None,
        payload,
    }
}

#[test]
fn observer_registry_contains_only_read_capabilities() {
    // Nine reads with prepare handlers, plus the registered actions,
    // which have none here: an action is prepared from the action registry
    // and sits behind annotate permissions the observer ceiling does not
    // hold — discoverable to every client, reachable by none of them
    // until the trader grants the annotator profile.
    const READ_CAPABILITIES: usize = 9;
    let contract = contract();
    let capabilities = contract.registry().capabilities().collect::<Vec<_>>();
    let actions = standard_actions::<Unreached, Unreached>(false)
        .unwrap()
        .descriptors()
        .count();
    assert_eq!(capabilities.len(), READ_CAPABILITIES + actions);
    assert_eq!(contract.capabilities().read_count(), READ_CAPABILITIES);
    let observer_ceiling = contract
        .registry()
        .permission_ceiling(&profile(OBSERVER_PROFILE_ID))
        .expect("the observer profile has a ceiling");
    // The analyst ceiling is the whole of the reading: the observer's
    // scopes plus the private ones. Every read sits inside it and no
    // write does, which is the property that makes it a read-only tier.
    let analyst_ceiling = contract
        .registry()
        .permission_ceiling(&profile(ANALYST_PROFILE_ID))
        .expect("the analyst profile has a ceiling");
    for capability in &capabilities {
        let reachable = capability.required_permissions.is_subset(&observer_ceiling);
        assert_eq!(
            capability.required_permissions.is_subset(&analyst_ceiling),
            capability.read_only,
            "{}: the analyst ceiling holds every read and nothing else",
            capability.id
        );
        assert!(
            !reachable || capability.read_only,
            "{}: only read-only capabilities sit inside the observer ceiling",
            capability.id
        );
        // No capability in this contract is destructive, and the reason
        // is documented on `super::recovery`'s descriptor: the flag is
        // coupled to an expected-revision check this host refuses, so
        // claiming it would advertise a guarantee nothing delivers. The
        // assertion that matters either way is that nothing which could
        // end a trade is reachable from the observer ceiling.
        assert!(
            !(capability.destructive && reachable),
            "{}: a destructive capability is inside the observer ceiling",
            capability.id
        );
    }
    assert!(
        capabilities
            .iter()
            .any(|capability| capability.id.as_str() == MARK_CAPABILITY_ID)
    );
}

/// A `Required` revision policy is a promise the tier has to keep. Asked
/// of `prepare` itself rather than of a constant, so the probe measures
/// the tier every connection is really admitted under: when it refuses a
/// supplied revision, no registered capability may require one, or a
/// client following the descriptor could never call it while one
/// omitting the protection would act unchecked.
#[test]
fn observer_tier_admits_every_required_revision() {
    use quantick_control::registry::RevisionPolicy;
    const PROBE: &str = "feed.reload";
    let contract = contract();
    let probe = contract
        .registry()
        .capabilities()
        .find(|capability| capability.id.as_str() == PROBE)
        .expect("the probe capability is registered");
    assert_ne!(
        probe.revision_policy,
        RevisionPolicy::Forbidden,
        "the probe must be one whose own policy accepts a revision"
    );
    let grant = contract
        .capabilities()
        .permissions()
        .iter()
        .map(|descriptor| descriptor.id.clone())
        .collect::<BTreeSet<_>>();
    contract
        .prepare(request(PROBE, json!({})), &grant)
        .expect("the probe is admitted without a revision");
    let mut revised = request(PROBE, json!({}));
    revised.expected_revisions.push(ModuleRevision {
        module_id: module("feed"),
        revision: WireU64::new(1),
    });
    let tier_admits_revisions = contract.prepare(revised, &grant).is_ok();
    let required = contract
        .registry()
        .capabilities()
        .filter(|capability| capability.revision_policy == RevisionPolicy::Required)
        .map(|capability| capability.id.to_string())
        .collect::<Vec<_>>();
    assert!(
        tier_admits_revisions || required.is_empty(),
        "{required:?} require an expected revision the observer tier refuses to receive"
    );
}
