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
//! A family with no section of its own takes the shared rules tightened by
//! each dated contract's section, in memory only: the trader's file is not
//! rewritten. A section the trader wrote for the family wins, and a stricter
//! dated one it leaves out is logged.

use std::collections::{BTreeMap, BTreeSet};

use super::{LockHandle, LockRules, RouteDay, TradingLock};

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
        self.wanted.carry_sections(families);
        let now_ms = self.now_ms;
        // A saved day is today's only once a date is told.
        let Some(day) = self.day.as_mut().filter(|_| self.dated) else {
            return;
        };
        self.changed |= day.rules.carry_sections(families);
        for (from, old) in day.routes.clone() {
            let Some((route, asset)) = from.split_once(':') else {
                continue;
            };
            if old == RouteDay::default() {
                continue;
            }
            for family in families(asset) {
                let to = format!("{route}:{family}");
                let folded = self.folded.entry(to.clone()).or_default();
                let seen = folded.get(&from);
                if seen == Some(&old) {
                    continue;
                }
                let rules = day.rules.for_asset(&family).clone();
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
}

impl LockRules {
    /// Give each family the stricter rules its dated contracts' sections
    /// hold; whether any rule changed.
    fn carry_sections(&mut self, families: Families<'_>) -> bool {
        let mut carried: BTreeMap<String, Self> = BTreeMap::new();
        for asset in self.assets.keys() {
            let dated = self.judging(asset);
            for family in families(asset) {
                let now = carried.get(&family).cloned();
                let mut rules = now.unwrap_or_else(|| self.judging(&family));
                if !rules.loosens_alone(&dated) {
                    continue;
                }
                if self.assets.contains_key(&family) {
                    tracing::warn!(
                        target: "quantick::app",
                        schema_version = 1_u8,
                        event_code = "TRADING_LOCK_STRICTER_RULE_LEFT_OUT",
                        asset = asset.as_str(),
                        family = family.as_str(),
                        action = "the_familys_own_section_applies",
                        "a contract's section is stricter than the one written for its family"
                    );
                    continue;
                }
                rules.tighten(&dated);
                carried.insert(family, rules);
            }
        }
        let any = !carried.is_empty();
        self.assets.extend(carried);
        any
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
