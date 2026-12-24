//! A dated contract's day and rules, carried to the family its feed now
//! declares: what `WINZ26` lost today is lost on `WIN*` too.
//!
//! Contract: the host says which families a held asset trades as
//! ([`LockHandle::carry_families`]), before an account is told its asset; no
//! family is guessed from a name. The old ledger stays as it was, and what was
//! folded of it is kept with the day ([`super::store::FOLDED_FILE`]), so a
//! restart folds nothing twice. A route's bare ledger names no asset and
//! moves nowhere: it already stands for every one. How two days join is
//! [`super::RouteDay::fold_in`]'s.
//!
//! A family with no section of its own is judged by the shared rules
//! tightened by each dated contract's section, worked out anew from the rules
//! wanted whenever a day takes them. It is never one of the rules wanted, so
//! an edit of the shared rules reaches the family and the trader's file never
//! holds it. A section the trader wrote for the family wins, and a stricter
//! dated one it leaves out is logged.

use std::collections::{BTreeMap, BTreeSet};

use super::{LockHandle, LockRules, RouteAsset, RouteDay, TradingLock};

/// The families a held asset now trades as; none while its key stands.
type Families<'a> = &'a dyn Fn(&str) -> BTreeSet<String>;

impl LockHandle {
    /// Carry the day and the rules of every asset `families` names a family
    /// for. See the module docs.
    pub fn carry_families(&self, families: Families<'_>) {
        self.0.borrow_mut().carry_families(families);
    }
}

impl TradingLock {
    fn carry_families(&mut self, families: Families<'_>) {
        let day = self.day.as_ref();
        let sections = [Some(&self.wanted), self.last_good.as_ref()]
            .into_iter()
            .flatten()
            .chain(day.map(|day| &day.rules))
            .flat_map(|rules| rules.assets.keys().map(String::as_str));
        let ledgers = day.into_iter().flat_map(|day| day.routes.keys());
        self.families = sections
            .chain(ledgers.map(|key| RouteAsset::asset_of(key)))
            .map(|asset| (asset.to_owned(), families(asset)))
            .filter(|(_, families)| !families.is_empty())
            .collect();
        self.wanted.warn_left_out(&self.families);
        let now_ms = self.now_ms;
        // A saved day is today's only once a date is told.
        let Some(day) = self.day.as_mut().filter(|_| self.dated) else {
            return;
        };
        let rules = day.rules.for_families(&self.families);
        if day.rules != rules {
            day.rules = rules;
            self.changed = true;
        }
        for (from, old) in day.routes.clone() {
            let Some((route, asset)) = from.split_once(':') else {
                continue;
            };
            if old == RouteDay::default() {
                continue;
            }
            for family in self.families.get(asset).into_iter().flatten() {
                let to = format!("{route}:{family}");
                let folded = self.folded.entry(to.clone()).or_default();
                let seen = folded.get(&from);
                if seen == Some(&old) {
                    continue;
                }
                let rules = day.rules.for_asset(family).clone();
                let ledger = day.routes.entry(to.clone()).or_default();
                ledger.fold_in(&old, seen, &rules, now_ms);
                tracing::info!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "TRADING_LOCK_DAY_CARRIED",
                    from = from.as_str(),
                    to = to.as_str(),
                    again = seen.is_some(),
                    locked = ledger.locked.is_some(),
                    action = "folded_into_the_family",
                    "a contract's day now counts on its asset family"
                );
                folded.insert(from.clone(), old.clone());
                self.changed = true;
            }
        }
        self.trip_cutoff();
    }

    /// `rules` as the trader set them: a form opened on the rules in force
    /// hands back the sections a family was given here, which are not his.
    pub(super) fn without_carried(&self, mut rules: LockRules) -> LockRules {
        let wanted = self.wanted.for_families(&self.families);
        let day = self.day.as_ref().map(|day| &day.rules);
        for family in self.families.values().flatten() {
            let set = rules.assets.get(family);
            let given = |shown: &LockRules| shown.assets.get(family) == set;
            if set.is_some()
                && !self.wanted.assets.contains_key(family)
                && (given(&wanted) || day.is_some_and(given))
            {
                rules.assets.remove(family);
            }
        }
        rules
    }
}

impl LockRules {
    /// These rules with a section for each family that has none and whose
    /// contracts hold a stricter one.
    pub(super) fn for_families(&self, families: &BTreeMap<String, BTreeSet<String>>) -> Self {
        let mut rules = self.clone();
        for (asset, family) in self.sections_of(families) {
            let dated = self.judging(asset);
            let mut judged = rules.judging(family);
            if !self.assets.contains_key(family) && judged.loosens_alone(&dated) {
                judged.tighten(&dated);
                rules.assets.insert(family.clone(), judged);
            }
        }
        rules
    }

    /// Log each contract's section stricter than the family's own.
    fn warn_left_out(&self, families: &BTreeMap<String, BTreeSet<String>>) {
        let rules = self.for_families(families);
        for (asset, family) in self.sections_of(families) {
            if rules.judging(family).loosens_alone(&self.judging(asset)) {
                tracing::warn!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "TRADING_LOCK_STRICTER_RULE_LEFT_OUT",
                    asset = asset.as_str(),
                    family = family.as_str(),
                    action = "the_familys_own_section_applies",
                    "a contract's section is stricter than the one written for its family"
                );
            }
        }
    }

    /// Each section of these rules with each family its asset trades as.
    fn sections_of<'a>(
        &'a self,
        families: &'a BTreeMap<String, BTreeSet<String>>,
    ) -> impl Iterator<Item = (&'a String, &'a String)> {
        self.assets.keys().flat_map(|asset| {
            let families = families.get(asset).into_iter().flatten();
            families.map(move |family| (asset, family))
        })
    }

    /// The rules judging `asset`, as a section of their own.
    fn judging(&self, asset: &str) -> Self {
        Self {
            enabled: true,
            mode: self.mode_for(asset),
            assets: BTreeMap::new(),
            ..self.for_asset(asset).clone()
        }
    }
}
