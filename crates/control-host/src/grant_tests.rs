//! The grant's rules over the authority table's own permissions and profiles.

use std::sync::Arc;
use std::time::Duration;

use super::*;
use crate::authority::GRANTABLE_PROFILE_IDS;
use crate::clock::HostClock;
use crate::contract::CapabilityContract;
use crate::projection::ProjectionRegistry;

struct NoClock;

impl HostClock for NoClock {
    fn unix_ms(&self) -> i64 {
        0
    }
    fn monotonic(&self) -> Duration {
        Duration::ZERO
    }
}

/// `scopes` granted out of every permission the authority table registers.
fn grant(scopes: &str) -> Result<BTreeSet<PermissionId>, GrantError> {
    let registered: Vec<PermissionId> = (crate::authority::permissions().into_iter())
        .map(|descriptor| descriptor.id)
        .collect();
    parse_grant(scopes, &registered)
}

/// The contract the authority table builds, whose registry flattens every
/// profile's ceiling.
fn authority_contract() -> CapabilityContract<()> {
    let projections = ProjectionRegistry::<()>::new(Arc::new(NoClock));
    crate::authority::builder()
        .and_then(|builder| builder.build(&projections))
        .expect("the authority table builds")
}

mod gateway_tests {
    use super::*;

    /// The panel may not promise what the contract will refuse.
    ///
    /// Every annotate capability requires the `annotate` floor *and* its own
    /// scope. Granting a scope alone used to raise the ceiling to `annotator`
    /// and put "answering on the chart" on the status line over a connection
    /// that was then denied every call it made.
    #[test]
    fn granting_an_annotate_scope_grants_the_floor_every_capability_also_needs() {
        let scopes = grant("all-reads,annotate.chart").expect("the test grants registered scopes");

        assert!(
            grants_annotate(&scopes),
            "the panel says the window can be answered on"
        );
        assert!(
            scopes
                .iter()
                .any(|permission| permission.as_str() == ANNOTATE_PERMISSION_ID),
            "so the floor every annotate capability requires has to be there too"
        );

        // The contrast: the floor on its own opens nothing, so it must not
        // make the status line claim the window can be answered on.
        let floor_only = grant("all-reads,annotate").expect("the test grants registered scopes");
        assert!(
            !grants_annotate(&floor_only),
            "a floor with no scope under it answers on nothing"
        );
    }
}

mod analyst_tier_tests {
    use super::*;

    /// A private read granted is the analyst ceiling handed out. Ticking one
    /// is the whole condition: the scope is ceilinged at the tier, so a
    /// connection capped at the floor is refused every call that needs it,
    /// however loudly the trader ticked the box.
    #[test]
    fn granting_a_private_read_reaches_the_analyst_profile() {
        for scopes in [
            "analyst-tier",
            "observe.paper",
            "observe.evidence,observe.screenshot",
        ] {
            let granted = grant(scopes).expect("the private reads are registered permissions");
            assert!(grants_analyst(&granted), "`{scopes}` opens the tier");
            assert_eq!(
                ceiling(&granted).as_str(),
                ANALYST_PROFILE_ID,
                "`{scopes}` is refused under the read-only floor"
            );
        }
    }

    /// The safe defaults are the ordinary reads, and they stay at the floor:
    /// enabling access the way the panel's own button does hands out no
    /// private read and no tier above the observer.
    #[test]
    fn the_safe_default_grant_stays_at_the_observer_floor() {
        let scopes = grant("all-reads").expect("the safe defaults are registered permissions");
        assert!(
            !grants_analyst(&scopes),
            "no private read is granted by omission"
        );
        assert_eq!(ceiling(&scopes).as_str(), OBSERVER_PROFILE_ID);
    }

    /// One unknown token refuses the whole grant; a grant of nothing but
    /// separators is the `observe` floor; the annotate tier reaches the
    /// annotator ceiling on its own floor.
    #[test]
    fn a_grant_is_refused_whole_or_raised_to_its_floor() {
        assert!(
            grant("observe.chart,not.a.scope").is_err(),
            "no partial grant"
        );
        let empty = grant(" , ").expect("an empty grant is valid");
        let ids: Vec<_> = empty.iter().map(PermissionId::as_str).collect();
        assert_eq!(ids, ["observe"]);
        let annotate = grant("annotate-tier").expect("the annotate tier is registered");
        assert!(grants_annotate(&annotate));
        assert!(annotate.iter().any(|id| id.as_str() == "annotate"));
        assert_eq!(ceiling(&annotate).as_str(), ANNOTATOR_PROFILE_ID);
    }

    /// The tier reads and does not write: a trader who ticks every private
    /// read gets no annotate or cockpit grant out of it.
    #[test]
    fn the_analyst_tier_carries_no_write_grant() {
        let scopes = grant("analyst-tier").expect("the private reads are registered permissions");
        assert!(!grants_annotate(&scopes), "the analyst writes nothing");
        assert!(!grants_cockpit(&scopes), "the analyst rearranges nothing");
    }

    /// A write tier already contains the private reads, so a grant holding
    /// both names the higher ceiling — the one that covers both — exactly as
    /// the cockpit does over the annotator.
    #[test]
    fn a_write_grant_beside_a_private_read_names_the_higher_ceiling() {
        let scopes = grant("analyst-tier,annotate,annotate.chart").expect("registered permissions");
        assert!(grants_analyst(&scopes));
        assert_eq!(ceiling(&scopes).as_str(), ANNOTATOR_PROFILE_ID);
    }
}

mod cockpit_tier_tests {
    use super::*;

    /// A profile no code path constructs is a tier nothing can reach.
    ///
    /// The seven `layout.*` capabilities shipped registered, catalogued and
    /// refused at the gate, because the ceiling knew only the observer and
    /// the annotator. Nothing failed: the registry was valid, the schema
    /// published, the catalog complete — and every call was denied. A
    /// capability set is not delivered until a connection can hold the ceiling
    /// it needs, so that is what this asserts.
    #[test]
    fn granting_the_cockpit_scopes_reaches_the_cockpit_profile() {
        let scopes =
            grant("cockpit,cockpit.layout").expect("the cockpit scopes are registered permissions");
        assert!(
            grants_cockpit(&scopes),
            "the floor and a scope together open the tier"
        );
        assert_eq!(
            ceiling(&scopes).as_str(),
            COCKPIT_PROFILE_ID,
            "the layout capabilities are refused under any lower ceiling"
        );
    }

    /// The retry matrix says which capabilities no grant reaches by asking
    /// which ceilings a grant can hand out, and that list is only true while
    /// [`ceiling`] never returns anything else. So every tier grant the panel
    /// can make — none, each tier, and `trade` — is asked for its ceiling
    /// here; the observer contract's tests ask the whole selectable grant.
    #[test]
    fn no_grant_hands_out_a_ceiling_outside_the_grantable_list() {
        for scopes in [
            "",
            "all-reads",
            "analyst-tier",
            "annotate-tier",
            "cockpit,cockpit.layout",
            "trade",
        ] {
            let ceiling = ceiling(&grant(scopes).expect("registered permissions"));
            assert!(
                GRANTABLE_PROFILE_IDS.contains(&ceiling.as_str()),
                "granting `{scopes}` handed out `{ceiling}`, which the retry matrix \
                 believes no grant reaches"
            );
        }
    }

    /// The other direction, and the one the layout tier was shipped broken
    /// by: every ceiling the list says a grant can hand out is a ceiling some
    /// grant actually produces. A tier added to `GRANTABLE_PROFILE_IDS` and
    /// not to [`ceiling`] is registered, catalogued and unreachable, and the
    /// test above cannot see it because it only checks that nothing *extra*
    /// comes out.
    #[test]
    fn every_grantable_ceiling_is_reached_by_some_grant() {
        let grants = [
            "",
            "analyst-tier",
            "annotate-tier",
            "annotate-tier,cockpit,cockpit.layout",
        ];
        let reached: BTreeSet<String> = grants
            .iter()
            .map(|scopes| {
                let granted = grant(scopes).expect("registered permissions");
                ceiling(&granted).as_str().to_owned()
            })
            .collect();
        for ceiling in GRANTABLE_PROFILE_IDS {
            assert!(
                reached.contains(ceiling),
                "`{ceiling}` is listed as grantable and no grant produces it"
            );
        }
    }

    /// The floor alone opens nothing, and a scope without the floor opens
    /// nothing either — every cockpit capability requires both, so claiming
    /// the tier on half of it would put a grant on the panel that is refused
    /// on every call.
    #[test]
    fn half_the_cockpit_grant_is_not_the_cockpit_tier() {
        for scopes in ["cockpit", "cockpit.layout"] {
            let granted = grant(scopes).expect("registered permission");
            assert!(
                !grants_cockpit(&granted),
                "{scopes} alone must not open the tier"
            );
            assert_ne!(ceiling(&granted).as_str(), COCKPIT_PROFILE_ID);
        }
    }

    /// The annotate tier is untouched by the new one: a trader who granted
    /// only the chart scopes gets exactly what that consent text describes.
    #[test]
    fn the_annotate_tier_does_not_pick_up_the_cockpit_ceiling() {
        let scopes = grant("annotate,annotate.chart").expect("registered permissions");
        assert!(grants_annotate(&scopes));
        assert!(
            !grants_cockpit(&scopes),
            "annotate must not carry a grant to rearrange the window"
        );
        assert_eq!(ceiling(&scopes).as_str(), ANNOTATOR_PROFILE_ID);
    }

    /// The tiers have to **nest**, not merely coexist.
    ///
    /// `handshake::authorize` intersects the requested and the granted ceiling
    /// and then demands that one of the two *be* that intersection — "profiles
    /// are built nested" is the comment it says so under. Two sibling write
    /// tiers overlap without nesting, and an incomparable pair is refused
    /// outright: a client asking for `--profile annotator` against a cockpit
    /// grant could not connect at all.
    #[test]
    fn the_cockpit_ceiling_contains_the_annotator_ceiling() {
        use quantick_control::handshake::ProfileAuthority;

        let contract = authority_contract();
        let registry = contract.registry();
        let ceiling = |id: &str| {
            registry
                .permission_ceiling(&ProfileId::new(id).expect("static profile ID is valid"))
                .expect("the profile is registered")
        };
        assert!(
            ceiling(ANNOTATOR_PROFILE_ID).is_subset(&ceiling(COCKPIT_PROFILE_ID)),
            "the two write tiers are siblings, so the handshake refuses any \
                 connection that names one against a grant holding the other"
        );
    }

    /// A trader who grants both tiers keeps both.
    ///
    /// The connection takes one ceiling, and every scope the human ticked has
    /// to survive it — `authorize` drops a granted scope the ceiling does not
    /// hold. Under a cockpit ceiling that was a sibling of the annotator, that
    /// meant ticking "rearrange my charts" silently switched off "answer on
    /// the chart".
    #[test]
    fn granting_both_tiers_keeps_every_scope_the_trader_ticked() {
        use quantick_control::handshake::ProfileAuthority;

        let scopes = grant("annotate,annotate.chart,cockpit,cockpit.layout")
            .expect("registered permissions");
        assert!(grants_annotate(&scopes));
        assert!(grants_cockpit(&scopes));

        let profile = ceiling(&scopes);
        let held = authority_contract()
            .registry()
            .permission_ceiling(&profile)
            .expect("the configured profile is registered");
        for scope in &scopes {
            assert!(
                held.contains(scope),
                "the {profile} ceiling drops the granted scope {scope}"
            );
        }
    }
}
