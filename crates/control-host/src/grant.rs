//! The scopes a trader grants the next connection, and the ceiling that grant
//! hands out.
//!
//! The gateway holds the set; every question about it is answered here, over
//! the authority table, so the window and a headless test read one rule.

use quantick_control::id::static_id;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use quantick_control::id::{PermissionId, ProfileId};

use crate::authority::{
    ANALYST_PROFILE_ID, ANNOTATE_PERMISSION_ID, ANNOTATOR_PROFILE_ID, COCKPIT_PERMISSION_ID,
    COCKPIT_PROFILE_ID, OBSERVE_PERMISSION_ID, OBSERVER_PROFILE_ID, default_grant,
    is_annotate_permission, is_annotate_scope, is_cockpit_scope, is_private_read,
};

/// Why a grant of scopes is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GrantError {
    /// A token that is neither a shorthand nor a registered permission ID.
    UnknownScope(String),
}

impl fmt::Display for GrantError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownScope(id) => write!(f, "`{id}` is not a registered scope"),
        }
    }
}

impl std::error::Error for GrantError {}

/// The scopes `scopes` grants, out of the `selectable` permissions.
///
/// Three shorthands, and nothing else is special: `all-reads` is the safe
/// default grant, `annotate-tier` is every scope of the annotate tier,
/// and `analyst-tier` every private read — because a trader who says "let
/// it answer on the chart", or "let it read my account", means the tier
/// rather than a list of IDs. Every other token is a registered
/// permission ID granting exactly itself — `annotate` included, which is
/// the tier's floor and opens nothing on its own. An unknown ID is refused
/// loudly rather than silently dropped: a typo that quietly grants less is
/// a debugging afternoon.
pub fn parse_grant<'a>(
    scopes: &str,
    selectable: impl IntoIterator<Item = &'a PermissionId>,
) -> Result<BTreeSet<PermissionId>, GrantError> {
    let known: BTreeMap<&str, &PermissionId> = selectable
        .into_iter()
        .map(|permission| (permission.as_str(), permission))
        .collect();
    let mut granted = BTreeSet::new();
    for token in scopes.split(',').map(str::trim).filter(|id| !id.is_empty()) {
        match token {
            "all-reads" => granted.extend(default_grant()),
            "annotate-tier" => granted.extend(
                known
                    .values()
                    .filter(|permission| is_annotate_permission(permission))
                    .map(|permission| (*permission).clone()),
            ),
            // The private reads as one token, for the same reason the
            // annotate tier has one: a harness or a trader granting "the
            // analyst tier" means the tier, not five scope IDs they have
            // to keep in step with the table.
            "analyst-tier" => granted.extend(
                known
                    .values()
                    .filter(|permission| is_private_read(permission))
                    .map(|permission| (*permission).clone()),
            ),
            id => match known.get(id) {
                Some(permission) => {
                    granted.insert((*permission).clone());
                }
                None => return Err(GrantError::UnknownScope(id.to_owned())),
            },
        }
    }
    // The floor every profile stands on, named rather than taken from the
    // front of a sorted set: a grant of scopes with no `observe` reaches
    // nothing at all, which is never what was meant.
    granted.insert(static_id(PermissionId::new(OBSERVE_PERMISSION_ID)));
    // The annotate tier's own floor, for the same reason: every annotate
    // capability requires it, so `annotate.chart` on its own would raise
    // the ceiling to `annotator` and then refuse every call made with it.
    if granted.iter().any(is_annotate_scope) {
        granted.insert(static_id(PermissionId::new(ANNOTATE_PERMISSION_ID)));
    }
    Ok(granted)
}

/// Whether any annotate scope is granted — the one question that decides
/// whether a client may answer on the chart.
///
/// The floor on its own opens nothing, so it never makes the status line
/// claim the window can be answered on — and a scope without the floor opens
/// nothing either, because every annotate capability requires both. Claiming
/// otherwise would put "answering on the chart" on the panel over a
/// connection that is refused every time.
#[must_use]
pub fn grants_annotate(scopes: &BTreeSet<PermissionId>) -> bool {
    scopes.iter().any(is_annotate_scope)
        && scopes
            .iter()
            .any(|permission| permission.as_str() == ANNOTATE_PERMISSION_ID)
}

/// Whether any private read is granted.
///
/// No floor of its own to check: every analyst scope stands on `observe`,
/// which every grant carries. One ticked private read is the whole tier's
/// condition, because one is already more than the observer floor may see.
#[must_use]
pub fn grants_analyst(scopes: &BTreeSet<PermissionId>) -> bool {
    scopes.iter().any(is_private_read)
}

/// Whether the grant may rearrange the window.
///
/// Same shape as [`grants_annotate`], and for the same reason: the floor on
/// its own opens nothing and a scope without the floor opens nothing either,
/// because every cockpit capability requires both.
#[must_use]
pub fn grants_cockpit(scopes: &BTreeSet<PermissionId>) -> bool {
    scopes.iter().any(is_cockpit_scope)
        && scopes
            .iter()
            .any(|permission| permission.as_str() == COCKPIT_PERMISSION_ID)
}

/// The ceiling a connection under this grant is given — always one of
/// [`crate::authority::GRANTABLE_PROFILE_IDS`]. It follows the scopes the
/// human ticked: no annotate scope, no annotator profile, however loudly a
/// client asks for one.
///
/// A profile no code path constructs is a tier nothing can reach: the
/// seven `layout.*` capabilities shipped registered, catalogued and
/// refused at the gate because this function knew only two profiles. The
/// cockpit tier is checked first because it is the higher ceiling — it
/// inherits the observer's reads, and a connection granted both tiers
/// needs the one that covers both. The analyst tier is checked last of
/// the three for the same reason: it is the lowest of them, and each of
/// the two above it already contains the private reads.
#[must_use]
pub fn ceiling(scopes: &BTreeSet<PermissionId>) -> ProfileId {
    let id = if grants_cockpit(scopes) {
        COCKPIT_PROFILE_ID
    } else if grants_annotate(scopes) {
        ANNOTATOR_PROFILE_ID
    } else if grants_analyst(scopes) {
        ANALYST_PROFILE_ID
    } else {
        OBSERVER_PROFILE_ID
    };
    static_id(ProfileId::new(id))
}

#[cfg(test)]
#[path = "grant_tests.rs"]
mod tests;
