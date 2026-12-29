//! Assets a declared family took over: `WINFUT` once `WIN*` is declared.
//!
//! Contract: the host says which ([`LockHandle::tell_moves`]); no name is guessed
//! here. What refuses entries on the old name's day refuses them on the
//! family too, and of all that stands the refusal that lasts longest is said. The
//! old name's losses are not counted there, so nothing here closes a position. A section written for the old name judges
//! nothing of the family: it is named, with the section to use
//! ([`MovedSection`]), and never applied by guess.

use std::collections::BTreeMap;

use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::Serialize;

use super::budget;
use super::day::Today;
use super::{LockHandle, LockMode, LockRefusal, LockRules, RouteAsset, RouteDay, TradingLock};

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

/// Each old name, and where it went.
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
    /// Every asset the host's feeds moved, told as often as the time, since the
    /// feeds' symbols are edited while the app runs. One whose symbol was
    /// taken off since keeps its families while it has a day here, until a
    /// restart: that lifts no lock.
    pub fn tell_moves(&self, moved: impl IntoIterator<Item = (String, AssetMove)>) {
        let mut lock = self.0.borrow_mut();
        let mut moves: Moves = moved.into_iter().collect();
        for (name, to) in std::mem::take(&mut lock.moves) {
            let kept =
                |day: &Today| (day.kept.routes()).any(|(key, _)| RouteAsset::asset_of(key) == name);
            if lock.day.as_ref().is_some_and(kept) {
                let AssetMove { families, .. } = moves.entry(name).or_insert_with(|| to.clone());
                let gone = |family: &String| !families.contains(family);
                let before: Vec<_> = to.families.into_iter().filter(gone).collect();
                families.extend(before);
            }
        }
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
                let mut why = why(name, family, to.still_used, sections.contains_key(family))?;
                let others = (sections.keys()).filter(|other| {
                    let moved = self.moves.get(*other);
                    *other != name && moved.is_some_and(|to| to.families.contains(family))
                });
                let others: Vec<_> = others.map(|other| section(other)).collect();
                if !sections.contains_key(family) && !others.is_empty() {
                    why = format!(
                        "{why}. Do this for one section only: {} is for {family} too, and the file takes a single {}, so choose which rules it gets",
                        others.join(", "),
                        section(family)
                    );
                }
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
            "{old} no longer applies: {name} is part of {family} now, under the rules shared by all. Rename every heading of it: {old} becomes {new}, and one with more after the name keeps that part"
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
    /// What is left of it, if it is a pause; anything else ends with the date.
    pub lasts_ms: Option<i64>,
    /// An old name's day holds it.
    pub old: bool,
}

impl Breach {
    /// Whether it refuses under `rules`, instead of only warning.
    pub fn refuses(&self, rules: &LockRules) -> bool {
        self.always || rules.mode == LockMode::Refuse
    }

    fn lasts(&self) -> i64 {
        self.lasts_ms.unwrap_or(i64::MAX)
    }
}

/// A refusal before a warning, then the one that lasts longest; the first of equals.
fn longest(rules: &LockRules, all: impl Iterator<Item = Breach>) -> Option<Breach> {
    let rank = |one: &Breach| (one.refuses(rules), one.lasts());
    all.reduce(|best, next| {
        if rank(&best) < rank(&next) {
            next
        } else {
            best
        }
    })
}

/// Too little is left of the daily limit for any entry.
fn no_budget(rules: &LockRules, ledger: &RouteDay, open: Decimal) -> Option<Breach> {
    Some(Breach {
        refusal: budget::standing(rules, ledger, open)?,
        always: false,
        lasts_ms: None,
        old: false,
    })
}

impl Today {
    /// What stands against any entry on `at` with `open` points open
    /// ([`Self::breach_here`], then its budget); of that and what refuses on the
    /// day of a name its family took over, the [`longest`].
    pub(super) fn breach(
        &self,
        at: RouteAsset<'_>,
        rules: &LockRules,
        now_ms: i64,
        open: Decimal,
        moves: &Moves,
    ) -> Option<Breach> {
        let empty = RouteDay::default();
        let ledger = self.kept.ledger(at).unwrap_or(&empty);
        let own = || {
            let here = self.breach_here(at, rules, now_ms).into_iter();
            here.chain(no_budget(rules, ledger, open))
        };
        let old = (moves.iter()).filter(|(_, to)| to.families.iter().any(|to| to == at.asset));
        let old = old.filter_map(|(name, _)| self.stood_on(at, name, now_ms));
        match longest(rules, old) {
            None => own().next(),
            old => longest(rules, own().chain(old)),
        }
    }

    /// What refuses entries on the day of `name`, by its own rules, as said to
    /// entries on `at`. A day that only warns there holds nothing here.
    fn stood_on(&self, at: RouteAsset<'_>, name: &str, now_ms: i64) -> Option<Breach> {
        let old = RouteAsset {
            route: at.route,
            asset: name,
        };
        let ledger = self.kept.ledger(old)?;
        let rules = self.rules.for_asset(name);
        let stood = (self.breach_here(old, rules, now_ms).into_iter()).chain(no_budget(
            rules,
            ledger,
            Decimal::ZERO,
        ));
        let mut stood = longest(rules, stood).filter(|stood| stood.refuses(rules))?;
        stood.refusal.sentence = format!(
            "{name} is part of {} now, and its day stands: {}",
            at.asset, stood.refusal.sentence
        );
        (stood.always, stood.old) = (true, true);
        Some(stood)
    }
}

#[cfg(test)]
#[path = "moved_tests.rs"]
mod moved_tests;
