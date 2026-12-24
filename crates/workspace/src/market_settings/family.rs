//! A market whose asset became a family its feed declares (`WINZ26` to
//! `WIN*`): what it holds is copied to the family once, and stays where it
//! was. The caller says which families; none is guessed from a name.
use super::{DrawingKey, MarketKey, MarketSettings, PaneRole};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// One market carried into its family.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(super) struct FamilyMove {
    venue: String,
    from: String,
    to: String,
}

impl MarketSettings {
    /// Copy the drawings and preferences of every market `families` names a
    /// family for, each move once ([`Self::carry_market`]). A family that
    /// already holds anything keeps its own preferences: one left on is not
    /// written, so nothing tells it from one never set. Returns how many
    /// markets were carried.
    pub fn carry_families(&mut self, families: impl Fn(&MarketKey) -> BTreeSet<String>) -> usize {
        let held: BTreeSet<MarketKey> = (self.drawings.iter())
            .map(|set| set.key().market)
            .chain(self.bar_progress_off.iter().cloned())
            .chain((self.drawing_autosave_off.iter()).map(|off| off.market.clone()))
            .collect();
        let mut moved = 0;
        for from in &held {
            for asset in families(from) {
                let to = MarketKey {
                    venue: from.venue.clone(),
                    asset,
                };
                let step = FamilyMove {
                    venue: from.venue.clone(),
                    from: from.asset.clone(),
                    to: to.asset.clone(),
                };
                if *from == to || !self.family_moves.insert(step) {
                    continue;
                }
                self.carry_market(from, &to);
                let floors = self.name_floors(from);
                self.raise_name_floors(&to, &floors);
                if !held.contains(&to) {
                    self.carry_preferences(from, &to);
                }
                moved += 1;
            }
        }
        moved
    }

    fn carry_preferences(&mut self, from: &MarketKey, to: &MarketKey) {
        if !self.bar_progress_on(from) {
            self.set_bar_progress(to, false);
        }
        let paused: Vec<_> = (self.drawing_autosave_off.iter())
            .filter(|off| off.market == *from)
            .map(|off| off.scope)
            .collect();
        for scope in paused {
            let key = DrawingKey {
                market: to.clone(),
                role: PaneRole::Flow,
                scope,
            };
            self.set_drawing_autosave(&key, false);
        }
    }
}
