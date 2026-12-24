//! Drawing documents scoped by venue/asset, stable workspace and named layout.
//! Pane roles and optional saved bar rules restrict timeframe visibility.
//! Unscoped legacy entries are retained until ownership can be resolved.
use crate::layout_document::{LayoutBook, LegacyDrawings, SavedDrawing, SavedOrigin};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

mod family;
mod names;
mod scoped;
pub use scoped::DrawingScope;
pub mod pane_marks;
pub use pane_marks::PaneWrite;

/// The market settings filename inside the cockpit home.
pub const MARKET_SETTINGS_FILE: &str = "market-settings.toml";

/// Bumped on breaking format changes; unknown versions are refused whole.
pub const FORMAT_VERSION: u32 = 2;

const ROLE_FLOW: &str = "flow";
const ROLE_CONTEXT: &str = "context:";
const ROLE_CONTEXT_SLOT: &str = "context-slot:";
const ROLE_ALL_TIMEFRAMES: &str = "all-timeframes";

/// The legacy pane address of the flow chart.
const LEGACY_FLOW_PANE: usize = 0;

/// The feed half of a market key while a tab plays a recording.
///
/// A recording is its own market: its prices are the recorded day's, not
/// the live venue's, so a level drawn on it belongs to the recording's
/// symbol under this name and never lands on the live chart of the same
/// symbol, nor on another tab streaming it.
pub const REPLAY_FEED_KEY: &str = "replay";

/// The market a tab's panes show, as `(feed, symbol)`: the live feed's, or —
/// while a recording plays — the recording's symbol under
/// [`REPLAY_FEED_KEY`]. The feed thread's market does not move for a
/// recording; the recording's symbol does.
#[must_use]
pub fn shown_market<'a>(
    live: (&'a str, &'a str),
    recording: Option<&'a str>,
) -> (&'a str, &'a str) {
    recording.map_or(live, |symbol| (REPLAY_FEED_KEY, symbol))
}

/// One market: a venue and the asset the config says a symbol belongs to.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct MarketKey {
    pub venue: String,
    pub asset: String,
}

/// Which chart of a market a drawing set belongs to.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub enum PaneRole {
    Flow,
    /// A context chart, at its bar rule as the config writes it (`time:1m`).
    Context {
        bars: String,
    },
    /// A context chart whose legacy file named only its address.
    ContextSlot(usize),
    /// Every chart of the market, at any bars: see [`pane_marks`].
    AllTimeframes,
    /// A role a newer build wrote: kept in the file and shown nowhere.
    Other(String),
}

impl From<String> for PaneRole {
    fn from(text: String) -> Self {
        if text == ROLE_FLOW {
            return Self::Flow;
        }
        if text == ROLE_ALL_TIMEFRAMES {
            return Self::AllTimeframes;
        }
        if let Some(slot) = text
            .strip_prefix(ROLE_CONTEXT_SLOT)
            .and_then(|slot| slot.parse().ok())
        {
            return Self::ContextSlot(slot);
        }
        if let Some(bars) = text.strip_prefix(ROLE_CONTEXT) {
            return Self::Context {
                bars: bars.to_owned(),
            };
        }
        Self::Other(text)
    }
}

impl From<PaneRole> for String {
    fn from(role: PaneRole) -> Self {
        match role {
            PaneRole::Flow => ROLE_FLOW.to_owned(),
            PaneRole::Context { bars } => format!("{ROLE_CONTEXT}{bars}"),
            PaneRole::ContextSlot(slot) => format!("{ROLE_CONTEXT_SLOT}{slot}"),
            PaneRole::AllTimeframes => ROLE_ALL_TIMEFRAMES.to_owned(),
            PaneRole::Other(text) => text,
        }
    }
}

/// Where a drawing set belongs: one market, on one pane role.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DrawingKey {
    pub market: MarketKey,
    pub role: PaneRole,
    pub scope: Option<DrawingScope>,
}

impl DrawingKey {
    /// The key of a pane: the flow chart, or a context chart at `context_bars`.
    #[must_use]
    pub fn of_pane(venue: &str, asset: String, context_bars: Option<String>) -> Self {
        Self {
            scope: None,
            market: MarketKey {
                venue: venue.to_owned(),
                asset,
            },
            role: context_bars.map_or(PaneRole::Flow, |bars| PaneRole::Context { bars }),
        }
    }

    /// The set every chart of `market` shows, whatever its bars.
    #[must_use]
    pub fn all_timeframes(market: MarketKey) -> Self {
        Self {
            scope: None,
            market,
            role: PaneRole::AllTimeframes,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct DrawingSet {
    venue: String,
    asset: String,
    role: PaneRole,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    scope: Option<DrawingScope>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    items: Vec<SavedDrawing>,
}

impl DrawingSet {
    fn key(&self) -> DrawingKey {
        DrawingKey {
            scope: self.scope,
            market: MarketKey {
                venue: self.venue.clone(),
                asset: self.asset.clone(),
            },
            role: self.role.clone(),
        }
    }

    fn is(&self, key: &DrawingKey) -> bool {
        self.is_market(&key.market) && self.scope == key.scope && self.role == key.role
    }

    fn is_market(&self, market: &MarketKey) -> bool {
        self.venue == market.venue && self.asset == market.asset
    }
}

/// What [`MarketSettings::absorb`] did, so a caller can say it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AbsorbReport {
    /// Entries moved out of the layouts into this store.
    pub moved: usize,
    /// Entries left out because this store already holds that very entry from
    /// that very source: a re-run of a migration, not a loss.
    pub already_held: usize,
}

/// Every market's settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MarketSettings {
    version: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    drawings: Vec<DrawingSet>,
    /// Markets whose last-price tag leaves out the forming bar's progress.
    /// The default is on, so only a market switched off is written: a set, so
    /// a hand-edited file out of order or with a market twice reads the same.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    bar_progress_off: BTreeSet<MarketKey>,
    /// Per market, the highest generated drawing name number each prefix
    /// ever reached: never lowered, so a deleted mark's name is not handed
    /// out again after a restart. See [`names`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    name_floors: Vec<names::MarketNameFloors>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    drawing_autosave_off: Vec<scoped::DrawingPreference>,
    /// Markets already carried into the asset family they became: once each,
    /// so a mark deleted there since never comes back.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    family_moves: BTreeSet<family::FamilyMove>,
}

impl Default for MarketSettings {
    fn default() -> Self {
        Self {
            version: FORMAT_VERSION,
            drawings: Vec::new(),
            bar_progress_off: BTreeSet::new(),
            name_floors: Vec::new(),
            drawing_autosave_off: Vec::new(),
            family_moves: BTreeSet::new(),
        }
    }
}

impl MarketSettings {
    /// Whether `market`'s last-price tag carries the forming bar's progress.
    #[must_use]
    pub fn bar_progress_on(&self, market: &MarketKey) -> bool {
        !self.bar_progress_off.contains(market)
    }

    /// Switch the progress line on `market`'s price tag; `true` when that
    /// changed anything, so the caller knows whether to save.
    pub fn set_bar_progress(&mut self, market: &MarketKey, on: bool) -> bool {
        if on {
            self.bar_progress_off.remove(market)
        } else {
            self.bar_progress_off.insert(market.clone())
        }
    }

    /// The drawings kept for `key`; none is an empty slice.
    #[must_use]
    pub fn drawings(&self, key: &DrawingKey) -> &[SavedDrawing] {
        self.drawings
            .iter()
            .find(|set| set.is(key))
            .map_or(&[], |set| set.items.as_slice())
    }

    /// Replace the drawings kept for `key`. An empty set removes the entry: a
    /// market the trader cleared carries no empty list around.
    ///
    /// Entries whose tool this build does not know are kept: the pane never
    /// held them, so a set written back from the pane would drop them, and a
    /// file from a newer build would lose a mark to an older one.
    pub fn replace(
        &mut self,
        key: &DrawingKey,
        mut items: Vec<SavedDrawing>,
        known_tool: impl Fn(&str) -> bool,
    ) {
        let index = self.drawings.iter().position(|set| set.is(key));
        if let Some(index) = index {
            items.extend(
                self.drawings[index]
                    .items
                    .iter()
                    .filter(|entry| !known_tool(&entry.tool))
                    .cloned(),
            );
        }
        match index {
            Some(index) if items.is_empty() => {
                self.drawings.remove(index);
            }
            Some(index) => self.drawings[index].items = items,
            None if items.is_empty() => {}
            None => self.insert(key, items),
        }
    }

    /// How many drawings the store keeps, over every market and role.
    #[must_use]
    pub fn drawing_count(&self) -> usize {
        self.drawings.iter().map(|set| set.items.len()).sum()
    }

    /// How many of `key`'s drawings the trader changed since `saved`: added,
    /// removed or edited, whichever side counts more. The sets are compared
    /// as multisets, so a duplicated mark counts as one added. What the chart
    /// derives is not an edit (see [`settled`]): a re-cut or a relaunch that
    /// moved a dated anchor's bar offset counts nothing.
    ///
    /// Linear in the common case: the equal ends (a mark added, moved or
    /// erased leaves the rest in place) are walked once, and only the middle
    /// is balanced, keyed by each entry's `Debug` text, which tells apart every
    /// entry `==` does but `-0.0` from `0.0`.
    #[must_use]
    pub fn drawing_changes(&self, saved: &Self, key: &DrawingKey) -> usize {
        let now: Vec<SavedDrawing> = self.drawings(key).iter().map(settled).collect();
        let then: Vec<SavedDrawing> = saved.drawings(key).iter().map(settled).collect();
        let head = now.iter().zip(&then).take_while(|(a, b)| a == b).count();
        let (now, then) = (&now[head..], &then[head..]);
        let ends = now.iter().rev().zip(then.iter().rev());
        let tail = ends.take_while(|(a, b)| a == b).count();
        let (now, then) = (&now[..now.len() - tail], &then[..then.len() - tail]);
        let mut balance: BTreeMap<String, isize> = BTreeMap::new();
        for (entries, sign) in [(now, 1), (then, -1)] {
            for entry in entries {
                *balance.entry(format!("{entry:?}")).or_default() += sign;
            }
        }
        let side = |positive: bool| -> usize {
            let counts = balance
                .values()
                .filter(|n| (**n > 0) == positive && **n != 0);
            counts.map(|n| n.unsigned_abs()).sum()
        };
        side(false).max(side(true))
    }

    /// Put `key`'s drawings back to what `saved` holds.
    pub fn restore(&mut self, saved: &Self, key: &DrawingKey) {
        self.drawings.retain(|set| !set.is(key));
        let items = saved.drawings(key).to_vec();
        if !items.is_empty() {
            self.insert(key, items);
        }
    }

    /// Every key the store holds drawings for, in key order.
    pub fn keys(&self) -> impl Iterator<Item = DrawingKey> + '_ {
        self.drawings.iter().map(DrawingSet::key)
    }

    /// Move a legacy slot's drawings to the context chart standing at that
    /// address, under its bar rule. Returns whether anything moved.
    pub fn claim_slot(&mut self, market: &MarketKey, slot: usize, bars: &str) -> bool {
        let key = DrawingKey {
            market: market.clone(),
            role: PaneRole::Context {
                bars: bars.to_owned(),
            },
            scope: None,
        };
        self.claim_scoped_slot(&key, slot)
    }

    fn claim_scoped_slot(&mut self, key: &DrawingKey, slot: usize) -> bool {
        let waiting = DrawingKey {
            role: PaneRole::ContextSlot(slot),
            ..key.clone()
        };
        let Some(index) = self.drawings.iter().position(|set| set.is(&waiting)) else {
            return false;
        };
        let items = self.drawings.remove(index).items;
        for item in items {
            self.push_renumbered(key, item);
        }
        true
    }

    /// [`Self::claim_slot`] for the pane about to show `key` from address `slot`.
    pub fn claim_for(&mut self, key: &DrawingKey, slot: usize) -> bool {
        match &key.role {
            PaneRole::Context { .. } => self.claim_scoped_slot(key, slot),
            _ => false,
        }
    }

    /// Copy a market's drawings onto another, role for role, for a contract roll
    /// between two assets; one asset is one market and nothing moves. `from`
    /// keeps its own: a tab still on the old contract and a later return to it
    /// lose nothing. What `to` holds stays, and a mark it already holds is not
    /// added twice, so rolling again duplicates nothing. Returns how many were
    /// added.
    pub fn carry_market(&mut self, from: &MarketKey, to: &MarketKey) -> usize {
        if from == to {
            return 0;
        }
        let leaving: Vec<(Option<DrawingScope>, PaneRole, Vec<SavedDrawing>)> = self
            .drawings
            .iter()
            .filter(|set| set.venue == from.venue && set.asset == from.asset)
            .map(|set| (set.scope, set.role.clone(), set.items.clone()))
            .collect();
        let mut carried = 0;
        for (scope, role, items) in leaving {
            let key = DrawingKey {
                scope,
                market: to.clone(),
                role,
            };
            for item in items {
                if !self
                    .drawings(&key)
                    .iter()
                    .any(|held| same_mark(held, &item))
                {
                    self.push_renumbered(&key, item);
                    carried += 1;
                }
            }
        }
        carried
    }

    /// Move every drawing a layout book still holds into this store, each
    /// labelled with the layout, contract and pane it came from.
    ///
    /// `asset` answers for a venue and a symbol. Nothing is merged away: two
    /// layouts holding the same mark are two entries, and so are two equal
    /// entries of one set. Only an entry this store held before this call, from
    /// that same source, is left out, so a launch that died between its two
    /// writes, or one old export imported twice, adds nothing.
    pub fn absorb(
        &mut self,
        book: &mut LayoutBook,
        asset: impl Fn(&str, &str) -> String,
    ) -> AbsorbReport {
        let mut report = AbsorbReport::default();
        let mut held_before: Vec<SavedDrawing> = self
            .drawings
            .iter()
            .flat_map(|set| &set.items)
            .filter(|item| item.origin.is_some())
            .cloned()
            .collect();
        for legacy in book.take_legacy_drawings() {
            let LegacyDrawings {
                layout,
                feed,
                symbol,
                pane,
                items,
            } = legacy;
            let key = DrawingKey {
                scope: None,
                market: MarketKey {
                    asset: asset(&feed, &symbol),
                    venue: feed.clone(),
                },
                role: legacy_role(pane),
            };
            for mut item in items {
                item.origin = Some(SavedOrigin {
                    layout: layout.clone(),
                    feed: feed.clone(),
                    symbol: symbol.clone(),
                    pane,
                    id: item.id,
                    fingerprint: fingerprint(&item),
                });
                // The source alone: a held entry may have moved or been re-saved since.
                if let Some(index) = held_before
                    .iter()
                    .position(|held| held.origin == item.origin)
                {
                    held_before.swap_remove(index);
                    report.already_held += 1;
                } else {
                    self.push_renumbered(&key, item);
                    report.moved += 1;
                }
            }
        }
        self.name_unnamed_drawings();
        report
    }

    /// Append `item`, giving it a new id only when the set already uses its own.
    fn push_renumbered(&mut self, key: &DrawingKey, mut item: SavedDrawing) {
        let Some(index) = self.drawings.iter().position(|set| set.is(key)) else {
            self.insert(key, vec![item]);
            return;
        };
        let items = &mut self.drawings[index].items;
        if item.id.is_some() && items.iter().any(|held| held.id == item.id) {
            let highest = items.iter().filter_map(|held| held.id).max().unwrap_or(0);
            item.id = Some(highest + 1);
        }
        items.push(item);
    }

    fn insert(&mut self, key: &DrawingKey, items: Vec<SavedDrawing>) {
        self.drawings.push(DrawingSet {
            venue: key.market.venue.clone(),
            asset: key.market.asset.clone(),
            role: key.role.clone(),
            scope: key.scope,
            items,
        });
        // Keyed order, so the file diffs cleanly whatever order the markets
        // were drawn on.
        self.drawings.sort_by_key(DrawingSet::key);
    }
}

fn legacy_role(pane: usize) -> PaneRole {
    if pane == LEGACY_FLOW_PANE {
        PaneRole::Flow
    } else {
        PaneRole::ContextSlot(pane)
    }
}

/// The same mark, whatever a pane did to it since. Its id is the holding pane's
/// and its bar offsets the series it was last anchored on, so neither says
/// whether two entries are one object.
fn same_mark(held: &SavedDrawing, item: &SavedDrawing) -> bool {
    let plain = |drawing: &SavedDrawing| {
        let mut drawing = drawing.clone();
        drawing.id = None;
        for point in &mut drawing.points {
            point.bar = 0.0;
        }
        drawing
    };
    plain(held) == plain(item)
}

/// An entry as the trader made it, without what the chart derives: its id is
/// the holding pane's, and a dated anchor's bar offset is re-derived from its
/// market time on every re-cut (flow bar size, timeframe) and relaunch. An
/// undated anchor keeps its offset, the only thing that places it.
fn settled(entry: &SavedDrawing) -> SavedDrawing {
    let mut entry = entry.clone();
    entry.id = None;
    for point in entry
        .points
        .iter_mut()
        .filter(|point| point.time_ms.is_some())
    {
        point.bar = 0.0;
    }
    entry
}

/// An entry's tool and anchors as a migration found them. FNV-1a: stable across
/// builds and platforms, unlike the standard hasher, because it goes in the file.
fn fingerprint(item: &SavedDrawing) -> u32 {
    const OFFSET: u32 = 0x811c_9dc5;
    const PRIME: u32 = 0x0100_0193;
    let mut hash = OFFSET;
    let mut feed = |bytes: &[u8]| {
        for byte in bytes {
            hash = (hash ^ u32::from(*byte)).wrapping_mul(PRIME);
        }
    };
    feed(item.tool.as_bytes());
    for point in &item.points {
        feed(&point.time_ms.unwrap_or(i64::MIN).to_le_bytes());
        feed(&point.price.to_bits().to_le_bytes());
    }
    hash
}

/// Why a market settings file was refused; its `Display` is the sentence a reader sees.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SettingsError {
    /// Not TOML of this shape.
    #[error("{0}")]
    Malformed(String),
    /// A format version this build does not read.
    #[error("market settings format version {0} (this build reads {ver})", ver = FORMAT_VERSION)]
    Version(u32),
}

/// Read a market settings file, naming every mark it brought without a name.
///
/// # Errors
/// Returns why the text is not a market settings file this build reads.
pub fn parse_settings(text: &str) -> Result<MarketSettings, SettingsError> {
    let mut settings: MarketSettings =
        toml::from_str(text).map_err(|error| SettingsError::Malformed(error.to_string()))?;
    if !matches!(settings.version, 1 | FORMAT_VERSION) {
        return Err(SettingsError::Version(settings.version));
    }
    settings.version = FORMAT_VERSION;
    settings.name_unnamed_drawings();
    Ok(settings)
}

/// # Errors
/// Returns the encoder's reason when the settings cannot be written as TOML.
pub fn to_text(settings: &MarketSettings) -> Result<String, toml::ser::Error> {
    toml::to_string_pretty(settings)
}

#[cfg(test)]
mod pane_marks_tests;
#[cfg(test)]
mod tests;
