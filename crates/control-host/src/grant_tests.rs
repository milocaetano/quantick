//! The grant's rules, asked the way the gateway asks them: a holder of the
//! configured scopes beside the contract the authority table builds.

use std::sync::Arc;
use std::time::Duration;

use quantick_control::registry::{ControlRegistry, PermissionDescriptor};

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

/// The contract the gateway checks a grant against: its permissions and
/// profiles are the authority table's, whatever capabilities dock into it.
struct Contract(CapabilityContract<()>);

impl Contract {
    fn registry(&self) -> &ControlRegistry {
        self.0.registry()
    }
    fn selectable_permissions(&self) -> impl Iterator<Item = &PermissionDescriptor> {
        (self.0.permissions().iter())
            .filter(|descriptor| descriptor.id.as_str() != OBSERVE_PERMISSION_ID)
    }
}

/// The gateway's seat for the next connection's grant, reduced to what the
/// grant decides: the scopes it holds and the contract that names them.
struct ControlAccess {
    contract: Contract,
    configured_scopes: BTreeSet<PermissionId>,
}

impl ControlAccess {
    fn new() -> Self {
        let projections = ProjectionRegistry::<()>::new(Arc::new(NoClock));
        let contract = crate::authority::builder()
            .and_then(|builder| builder.build(&projections))
            .expect("the authority table builds");
        Self {
            contract: Contract(contract),
            configured_scopes: default_grant(),
        }
    }
    fn configure_scopes(&mut self, scopes: &str) -> Result<(), String> {
        let selectable = self.contract.selectable_permissions();
        self.configured_scopes = parse_grant(scopes, selectable.map(|it| &it.id))?;
        Ok(())
    }
    fn grants_annotate(&self) -> bool {
        grants_annotate(&self.configured_scopes)
    }
    fn grants_analyst(&self) -> bool {
        grants_analyst(&self.configured_scopes)
    }
    fn grants_cockpit(&self) -> bool {
        grants_cockpit(&self.configured_scopes)
    }
    fn configured_profile(&self) -> ProfileId {
        ceiling(&self.configured_scopes)
    }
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
        let mut access = ControlAccess::new();
        access
            .configure_scopes("all-reads,annotate.chart")
            .expect("the test grants registered scopes");

        assert!(
            access.grants_annotate(),
            "the panel says the window can be answered on"
        );
        assert!(
            access
                .configured_scopes
                .iter()
                .any(|permission| permission.as_str() == ANNOTATE_PERMISSION_ID),
            "so the floor every annotate capability requires has to be there too"
        );

        // The contrast: the floor on its own opens nothing, so it must not
        // make the status line claim the window can be answered on.
        let mut floor_only = ControlAccess::new();
        floor_only
            .configure_scopes("all-reads,annotate")
            .expect("the test grants registered scopes");
        assert!(
            !floor_only.grants_annotate(),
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
            let mut access = ControlAccess::new();
            access
                .configure_scopes(scopes)
                .expect("the private reads are registered permissions");
            assert!(access.grants_analyst(), "`{scopes}` opens the tier");
            assert_eq!(
                access.configured_profile().as_str(),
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
        let mut access = ControlAccess::new();
        access
            .configure_scopes("all-reads")
            .expect("the safe defaults are registered permissions");
        assert!(
            !access.grants_analyst(),
            "no private read is granted by omission"
        );
        assert_eq!(access.configured_profile().as_str(), OBSERVER_PROFILE_ID);
    }

    /// One unknown token refuses the whole grant and keeps the one in force;
    /// a grant of nothing but separators is the `observe` floor; the annotate
    /// tier reaches the annotator ceiling on its own floor.
    #[test]
    fn a_grant_is_refused_whole_or_raised_to_its_floor() {
        let mut access = ControlAccess::new();
        let before = access.configured_scopes.clone();
        assert!(
            access
                .configure_scopes("observe.chart,not.a.scope")
                .is_err()
        );
        assert_eq!(access.configured_scopes, before, "no partial grant");
        access
            .configure_scopes(" , ")
            .expect("an empty grant is valid");
        let ids: Vec<_> = access
            .configured_scopes
            .iter()
            .map(PermissionId::as_str)
            .collect();
        assert_eq!(ids, ["observe"]);
        access
            .configure_scopes("annotate-tier")
            .expect("the annotate tier is registered");
        assert!(access.grants_annotate());
        assert!(
            access
                .configured_scopes
                .iter()
                .any(|id| id.as_str() == "annotate")
        );
        assert_eq!(access.configured_profile().as_str(), ANNOTATOR_PROFILE_ID);
    }

    /// The tier reads and does not write: a trader who ticks every private
    /// read gets no annotate or cockpit grant out of it.
    #[test]
    fn the_analyst_tier_carries_no_write_grant() {
        let mut access = ControlAccess::new();
        access
            .configure_scopes("analyst-tier")
            .expect("the private reads are registered permissions");
        assert!(!access.grants_annotate(), "the analyst writes nothing");
        assert!(!access.grants_cockpit(), "the analyst rearranges nothing");
    }

    /// A write tier already contains the private reads, so a grant holding
    /// both names the higher ceiling — the one that covers both — exactly as
    /// the cockpit does over the annotator.
    #[test]
    fn a_write_grant_beside_a_private_read_names_the_higher_ceiling() {
        let mut access = ControlAccess::new();
        access
            .configure_scopes("analyst-tier,annotate,annotate.chart")
            .expect("registered permissions");
        assert!(access.grants_analyst());
        assert_eq!(access.configured_profile().as_str(), ANNOTATOR_PROFILE_ID);
    }
}

mod cockpit_tier_tests {
    use super::*;

    /// A profile no code path constructs is a tier nothing can reach.
    ///
    /// The seven `layout.*` capabilities shipped registered, catalogued and
    /// refused at the gate, because `configured_profile` knew only the
    /// observer and the annotator. Nothing failed: the registry was valid, the
    /// schema published, the catalog complete — and every call was denied. A
    /// capability set is not delivered until a connection can hold the ceiling
    /// it needs, so that is what this asserts.
    #[test]
    fn granting_the_cockpit_scopes_reaches_the_cockpit_profile() {
        let mut access = ControlAccess::new();
        access
            .configure_scopes("cockpit,cockpit.layout")
            .expect("the cockpit scopes are registered permissions");
        assert!(
            access.grants_cockpit(),
            "the floor and a scope together open the tier"
        );
        assert_eq!(
            access.configured_profile().as_str(),
            COCKPIT_PROFILE_ID,
            "the layout capabilities are refused under any lower ceiling"
        );
    }

    /// The retry matrix says which capabilities no grant reaches by asking
    /// which ceilings a grant can hand out, and that list is only true while
    /// `configured_profile` never returns anything else. So every grant the
    /// panel can make — none, each tier, and every selectable scope at once,
    /// `trade` included — is asked for its ceiling here.
    #[test]
    fn no_grant_hands_out_a_ceiling_outside_the_grantable_list() {
        let everything = ControlAccess::new()
            .contract
            .selectable_permissions()
            .map(|descriptor| descriptor.id.as_str().to_owned())
            .collect::<Vec<_>>()
            .join(",");
        for scopes in [
            "",
            "all-reads",
            "analyst-tier",
            "annotate-tier",
            "cockpit,cockpit.layout",
            "trade",
            everything.as_str(),
        ] {
            let mut access = ControlAccess::new();
            access
                .configure_scopes(scopes)
                .expect("registered permissions");
            let ceiling = access.configured_profile();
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
    /// not to `configured_profile` is registered, catalogued and unreachable,
    /// and the test above cannot see it because it only checks that nothing
    /// *extra* comes out.
    #[test]
    fn every_grantable_ceiling_is_reached_by_some_grant() {
        let grants = [
            "",
            "analyst-tier",
            "annotate-tier",
            "annotate-tier,cockpit,cockpit.layout",
        ];
        let reached: std::collections::BTreeSet<String> = grants
            .iter()
            .map(|scopes| {
                let mut access = ControlAccess::new();
                access
                    .configure_scopes(scopes)
                    .expect("registered permissions");
                access.configured_profile().as_str().to_owned()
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
            let mut access = ControlAccess::new();
            access
                .configure_scopes(scopes)
                .expect("registered permission");
            assert!(
                !access.grants_cockpit(),
                "{scopes} alone must not open the tier"
            );
            assert_ne!(access.configured_profile().as_str(), COCKPIT_PROFILE_ID);
        }
    }

    /// The annotate tier is untouched by the new one: a trader who granted
    /// only the chart scopes gets exactly what that consent text describes.
    #[test]
    fn the_annotate_tier_does_not_pick_up_the_cockpit_ceiling() {
        let mut access = ControlAccess::new();
        access
            .configure_scopes("annotate,annotate.chart")
            .expect("registered permissions");
        assert!(access.grants_annotate());
        assert!(
            !access.grants_cockpit(),
            "annotate must not carry a grant to rearrange the window"
        );
        assert_eq!(access.configured_profile().as_str(), ANNOTATOR_PROFILE_ID);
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

        let access = ControlAccess::new();
        let registry = access.contract.registry();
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

        let mut access = ControlAccess::new();
        access
            .configure_scopes("annotate,annotate.chart,cockpit,cockpit.layout")
            .expect("registered permissions");
        assert!(access.grants_annotate());
        assert!(access.grants_cockpit());

        let profile = access.configured_profile();
        let ceiling = access
            .contract
            .registry()
            .permission_ceiling(&profile)
            .expect("the configured profile is registered");
        for scope in &access.configured_scopes {
            assert!(
                ceiling.contains(scope),
                "the {profile} ceiling drops the granted scope {scope}"
            );
        }
    }
}

/// The contract a fresh gateway checks every grant against.
fn contract() -> Contract {
    ControlAccess::new().contract
}

/// The access panel offers no way to grant the trade tier — and above
/// all not under "Read scopes for the next connection".
///
/// This is the same mistake the cockpit section's own comment records
/// being fixed once: a permission that matches neither of the panel's
/// two special cases falls through into the *first* section, which is
/// the read one. A grant that places orders, rendered under a heading
/// that promises reading only, is the worst kind of consent surface —
/// and here it would have been worse than useless besides, since
/// nothing can currently act on the tick.
#[test]
fn the_access_panel_never_offers_the_trade_scope() {
    let contract = contract();

    let trade: Vec<_> = contract
        .selectable_permissions()
        .filter(|descriptor| crate::authority::is_trade_permission(&descriptor.id))
        .collect();
    assert!(
        !trade.is_empty(),
        "the tier exists, or this test is guarding nothing"
    );
    for descriptor in &trade {
        assert!(
            descriptor.sensitive,
            "{}: a grant that touches a position is sensitive",
            descriptor.id
        );
    }

    // The read section's own filter, verbatim from `draw_panel_body`.
    let read_section: Vec<_> = contract
        .selectable_permissions()
        .filter(|descriptor| {
            !crate::authority::is_annotate_permission(&descriptor.id)
                && !crate::authority::is_cockpit_permission(&descriptor.id)
                && !crate::authority::is_trade_permission(&descriptor.id)
        })
        .collect();
    assert!(
        read_section
            .iter()
            .all(|descriptor| !crate::authority::is_trade_permission(&descriptor.id)),
        "no trade scope reaches the read section"
    );

    // Nor does either write section claim it, so it is offered nowhere.
    for other in [
        crate::authority::is_annotate_permission as fn(&PermissionId) -> bool,
        crate::authority::is_cockpit_permission as fn(&PermissionId) -> bool,
    ] {
        for descriptor in &trade {
            assert!(
                !other(&descriptor.id),
                "{}: the trade tier borrows no other section",
                descriptor.id
            );
        }
    }
}
