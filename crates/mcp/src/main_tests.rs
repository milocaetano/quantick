use super::{ANALYST_SCOPES, AVAILABLE_PROFILES, OBSERVER_SCOPES};

/// The committed capability catalog, as the application publishes it.
pub(super) const CATALOG: &str =
    include_str!("../../../schemas/control/observer-capability-catalog-v1.json");

/// The ceilings this adapter offers are the ceilings the instance
/// registers, and every one a grant can reach is offered.
///
/// `analyst` is spelled three times across the workspace — in the
/// registry, in the client and here — because the adapter depends on
/// `control-local` and not on the host. Three spellings with nothing
/// pinning them means a tier renamed in the registry leaves the adapter
/// offering a ceiling the handshake answers "unknown profile" to, which
/// reads to a client as the window being broken. The committed catalog is
/// what both sides publish, so it is what they are held against.
#[test]
fn the_adapter_offers_exactly_the_ceilings_a_grant_can_reach() {
    let catalog: serde_json::Value = serde_json::from_str(CATALOG).expect("the catalog parses");
    let registered: std::collections::BTreeSet<&str> = catalog["profiles"]
        .as_array()
        .expect("the catalog lists profiles")
        .iter()
        .filter_map(|profile| profile["id"].as_str())
        .collect();
    for profile in AVAILABLE_PROFILES {
        assert!(
            registered.contains(profile),
            "the adapter offers `{profile}`, which the instance does not register"
        );
    }
    // The other direction: a tier the trader can grant and the adapter
    // cannot ask for is a tier no client can use. "Can be granted" is
    // read from the catalog rather than imported — a profile that
    // ceilings a permission nothing hands out (`trade`, `denied`) is the
    // carve-out no grant reaches; every other registered profile is one
    // this adapter must offer.
    let ungrantable: std::collections::BTreeSet<&str> = catalog["permissions"]
        .as_array()
        .expect("the catalog lists permissions")
        .iter()
        .filter(|permission| permission["default_grant"] == "denied")
        .filter_map(|permission| permission["profile_ceilings"].as_array())
        .flatten()
        .filter_map(serde_json::Value::as_str)
        .collect();
    assert!(
        !ungrantable.is_empty(),
        "the catalog still carves out a tier nothing grants, or this half proves nothing"
    );
    for profile in registered.difference(&ungrantable) {
        assert!(
            AVAILABLE_PROFILES.contains(profile),
            "the trader can grant `{profile}` and the adapter cannot ask for it"
        );
    }
}

/// Every read this adapter can reach is a read it asked the scopes for.
///
/// The gateway intersects the requested scopes with the trader's grant, so
/// a scope this list forgets is refused *even after the trader ticks it* —
/// which reads to a client as a broken tool rather than a withheld one.
/// That is exactly how `quantick_capture_evidence` shipped in the first
/// draft of this branch: registered, advertised, and permanently answering
/// `control.scope_denied`.
///
/// So the lists are held against the registry rather than against memory,
/// per read-only ceiling: a module that registers a capability inside one
/// of them and forgets to widen the matching list fails here, and is told
/// which capability needs which scope.
#[test]
fn the_adapter_asks_for_every_scope_a_read_only_capability_needs() {
    let catalog: serde_json::Value = serde_json::from_str(CATALOG).expect("the catalog parses");
    // The analyst inherits the observer, so the scopes it asks for are
    // both lists — exactly as `serve` chains them.
    let analyst_scopes: Vec<&str> = OBSERVER_SCOPES
        .iter()
        .chain(ANALYST_SCOPES.iter())
        .copied()
        .collect();
    for (profile, asked) in [
        ("observer", OBSERVER_SCOPES.to_vec()),
        ("analyst", analyst_scopes),
    ] {
        let ceiling = ceiling_of(&catalog, profile);
        let mut missing = std::collections::BTreeSet::new();
        for capability in catalog["capabilities"]
            .as_array()
            .expect("the catalog lists capabilities")
        {
            let required = capability["required_permissions"]
                .as_array()
                .expect("a capability declares its permissions")
                .iter()
                .filter_map(serde_json::Value::as_str)
                .collect::<Vec<_>>();
            // Only the reads this ceiling could ever reach: an annotate
            // action is outside both of these profiles by design.
            if !required.iter().all(|id| ceiling.contains(id)) {
                continue;
            }
            for id in required {
                if !asked.contains(&id) {
                    missing.insert(format!("{id} (needed by {})", capability["id"]));
                }
            }
        }
        assert!(
            missing.is_empty(),
            "the `{profile}` connection never asks for these, so the gateway refuses them                  whatever the trader grants: {missing:?}"
        );
    }
}

/// Every permission a profile reaches, as the catalog publishes it: the
/// ones ceilinged there, plus everything the tiers below it hold, because
/// a profile inherits its ancestors' ceilings.
fn ceiling_of<'a>(
    catalog: &'a serde_json::Value,
    profile: &str,
) -> std::collections::BTreeSet<&'a str> {
    let profiles = catalog["profiles"]
        .as_array()
        .expect("the catalog lists profiles");
    let mut wanted = std::collections::BTreeSet::from([profile.to_owned()]);
    // The chain is shallow and the catalog lists it in full, so one pass
    // per profile is enough to close over `inherits`.
    for _ in 0..profiles.len() {
        for descriptor in profiles {
            let id = descriptor["id"].as_str().expect("a profile has an ID");
            if !wanted.contains(id) {
                continue;
            }
            for parent in descriptor["inherits"]
                .as_array()
                .expect("a profile lists what it inherits")
            {
                if let Some(parent) = parent.as_str() {
                    wanted.insert(parent.to_owned());
                }
            }
        }
    }
    catalog["permissions"]
        .as_array()
        .expect("the catalog lists permissions")
        .iter()
        .filter(|permission| {
            permission["profile_ceilings"]
                .as_array()
                .is_some_and(|ceilings| {
                    ceilings
                        .iter()
                        .filter_map(serde_json::Value::as_str)
                        .any(|id| wanted.contains(id))
                })
        })
        .filter_map(|permission| permission["id"].as_str())
        .collect()
}
