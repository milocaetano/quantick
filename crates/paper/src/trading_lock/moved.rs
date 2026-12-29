//! Assets a declared family took over: `WINFUT` once `WIN*` is declared.
//!
//! Contract: the host says which ([`LockHandle::tell_moves`]); no name is guessed
//! here. What stands against entries on the old name's day stands on the
//! family too, unless it only warned there, whichever is stricter; its losses are not counted there, so
//! nothing here closes a position. A section written for the old name judges
//! nothing of the family: it is named, with the section to use
//! ([`MovedSection`]), and never applied by guess.

use std::collections::BTreeMap;

use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::Serialize;

use super::budget;
use super::day::Today;
use super::{
    LockHandle, LockMode, LockRefusal, LockRule, LockRules, RouteAsset, RouteDay, TradingLock,
};

/// Where an asset went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetMove {
    /// The families that hold it now.
    pub families: Vec<String>,
    /// Some feed's charts still go by the old name.
    pub still_used: bool,
}

impl From<(Vec<String>, bool)> for AssetMove {
    /// As the feeds' config answers it: the families, and whether a feed still
    /// uses the old name.
    fn from((families, still_used): (Vec<String>, bool)) -> Self {
        Self {
            families,
            still_used,
        }
    }
}

/// Each old name with a section or a day here, and where it went.
pub(super) type Moves = BTreeMap<String, AssetMove>;

/// A rules section that judges nothing of the family its symbol is part of now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct MovedSection {
    /// The asset it is written for.
    pub section: String,
    /// The asset whose section applies.
    pub use_instead: String,
    /// What to do, in one sentence.
    pub why: String,
}

impl LockHandle {
    /// Ask the host's `move_of` each asset with a section or a day here. It is
    /// told as often as the time, since the feeds' symbols are edited while
    /// the app runs.
    pub fn tell_moves(&self, move_of: impl Fn(&str) -> Option<AssetMove>) {
        let mut lock = self.0.borrow_mut();
        let days = (lock.day.iter())
            .flat_map(|day| day.kept.routes().map(|(key, _)| RouteAsset::asset_of(key)));
        let moves = (lock.wanted.assets.keys().map(String::as_str))
            .chain(days)
            .filter_map(|asset| Some((asset.to_owned(), move_of(asset)?)))
            .collect();
        lock.moves = moves;
    }
}

impl TradingLock {
    /// The sections wanted that a family took the symbol of.
    pub(super) fn moved_sections(&self) -> impl Iterator<Item = MovedSection> + '_ {
        let sections = &self.wanted.assets;
        let moved = (sections.keys()).filter_map(|name| Some((name, self.moves.get(name)?)));
        moved.flat_map(move |(name, to)| {
            (to.families.iter()).filter_map(move |family| {
                let why = why(name, family, to.still_used, sections.contains_key(family))?;
                Some(MovedSection {
                    section: name.clone(),
                    use_instead: family.clone(),
                    why,
                })
            })
        })
    }
}

/// A section as the rules file writes it.
fn section(name: &str) -> String {
    let bare = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    if name.chars().all(bare) {
        format!("[assets.{name}]")
    } else {
        format!("[assets.\"{name}\"]")
    }
}

/// What to do about the section `name`; nothing where both sections are in use.
fn why(name: &str, family: &str, still_used: bool, has_own: bool) -> Option<String> {
    let (old, new) = (section(name), section(family));
    Some(match (still_used, has_own) {
        (true, true) => return None,
        (true, false) => format!(
            "{old} does not judge every chart of {name}: on some feeds it is part of {family} now, under the rules shared by all. Add {new} with the same rules"
        ),
        (false, false) => format!(
            "{old} no longer applies: {name} is part of {family} now, under the rules shared by all. Write its rules, those under its own headings included, as the one section {new}, then remove {old}"
        ),
        (false, true) => format!(
            "{old} no longer applies: {name} is part of {family} now, under {new}. Check the numbers there, then remove {old}"
        ),
    })
}

/// What stands against entries on an asset, by its own name or an old one.
pub(super) struct Breach {
    pub refusal: LockRefusal,
    /// It refuses in warn mode too.
    pub always: bool,
    /// An old name's day holds it; with what is left of that day's pause.
    pub old: Option<Option<i64>>,
}

impl Breach {
    /// Longest first: a pause ends within the date, any other lock with it.
    fn lasts(&self, own_pause: Option<i64>) -> i64 {
        match self.refusal.rule {
            LockRule::Pause => self.old.unwrap_or(own_pause).unwrap_or(0),
            _ => i64::MAX,
        }
    }
}

impl Today {
    /// What stands against any entry on `at` ([`Self::breach_here`]), or refuses
    /// on the day of a name its family took over: a refusal before a warning,
    /// then the one that lasts longest.
    pub(super) fn breach(
        &self,
        at: RouteAsset<'_>,
        rules: &LockRules,
        now_ms: i64,
        moves: &Moves,
    ) -> Option<Breach> {
        let own_pause = (self.kept.ledger(at)).and_then(|day| day.pause_left_ms(now_ms));
        let own = self.breach_here(at, rules, now_ms);
        let mut found = own.map(|(refusal, always)| Breach {
            refusal,
            always,
            old: None,
        });
        let old = (moves.iter()).filter(|(_, to)| to.families.iter().any(|to| to == at.asset));
        for stood in old.filter_map(|(name, _)| self.stood_on(at, name, now_ms)) {
            let stays = found.as_ref().is_some_and(|found| {
                (found.always || rules.mode == LockMode::Refuse)
                    && found.lasts(own_pause) >= stood.lasts(None)
            });
            if !stays {
                found = Some(stood);
            }
        }
        found
    }

    /// What refuses entries on the day of `name`, by its own rules, as said to
    /// entries on `at`. A day that only warns there holds nothing here.
    fn stood_on(&self, at: RouteAsset<'_>, name: &str, now_ms: i64) -> Option<Breach> {
        let old = RouteAsset {
            route: at.route,
            asset: name,
        };
        let ledger: &RouteDay = self.kept.ledger(old)?;
        let rules = self.rules.for_asset(name);
        let (mut refusal, always) = self.breach_here(old, rules, now_ms).or_else(|| {
            budget::standing(rules, ledger, Decimal::ZERO).map(|refusal| (refusal, false))
        })?;
        if !always && rules.mode == LockMode::Warn {
            return None;
        }
        refusal.sentence = format!(
            "{name} is part of {} now, and its day stands: {}",
            at.asset, refusal.sentence
        );
        Some(Breach {
            refusal,
            always: true,
            old: Some(ledger.pause_left_ms(now_ms)),
        })
    }
}

#[cfg(test)]
#[path = "moved_tests.rs"]
mod moved_tests;
