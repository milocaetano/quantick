//! Layout documents and compatibility rules, independent of chart runtime and storage.
//!
//! Layout tabs: named sets of indicators and drawings a chart pane switches
//! between — the strip along the bottom of the canvas, acting on the focused
//! pane. Two panes may show two layouts side by side.
//!
//! A trader keeps more than one way of reading a market. One layout holds
//! the moving averages and the session profile; another holds nothing but
//! the levels drawn by hand; a third is the one for the open. The strip
//! keeps them a click apart, and the file keeps them across launches, so a
//! set of indicators is placed once and never again.
//!
//! **Two scopes, deliberately different.** A layout's *indicators* are shared
//! by every pane of every open market: the moment the layout holding `EMA
//! 20` is active, every chart shows an `EMA 20` computed over its own bars.
//! *Drawings* are not the layout's at all: a level belongs to its market,
//! whichever layout shows it, and is kept in the market store under
//! `DrawingKey`: venue, asset and pane role
//! ([`crate::market_settings`]). A drawing marked "show on all
//! timeframes" is stored once for its market and shown on every pane of that
//! market showing the strip layout it belongs to ([`SavedDrawing::layout`]);
//! its own "All windows" shows it on every pane of the market whatever layout.
//!
//! **The layout is the source of truth; panes materialise it.** The app
//! holds one [`LayoutBook`] and keeps every pane's indicator set equal to the
//! active layout's, so "add an indicator" is one edit here and a fan-out to
//! the panes, never a per-pane collection that drifts. Autosaved, debounced,
//! off the frame path, into one file in the cockpit home that travels in the
//! workspace bundle.
//!
//! **Migration.** The layouts file replaces `indicators-state.toml`, which
//! remembered one tab's flow pane. A cockpit that has the old file and not
//! this one opens with its set inside "Layout 1", so nobody loses the
//! indicators they had.
//!
use crate::indicator_document::SavedIndicator;
use quantick_engine::invariant::Invariant;
#[path = "layout_persistence.rs"]
mod persistence;
use serde::{Deserialize, Serialize};

/// Bumped on breaking format changes; unknown versions are refused whole.
pub const FORMAT_VERSION: u32 = 1;

/// How many layouts a workspace may hold.
///
/// A strip, not a library: past this the tabs are narrower than their names
/// and the one the trader wants is harder to find than it is to rebuild. The
/// first nine are also the ones a number key reaches.
pub const MAX_LAYOUTS: usize = 12;

/// Longest a layout name may be. It sits in a tab a few dozen pixels wide;
/// a name that does not fit is a name the trader cannot read back.
pub const MAX_LAYOUT_NAME: usize = 24;

/// What a fresh layout is called before the trader names it: `Layout 1`,
/// `Layout 2`, … — the first free number, so deleting one never leaves two
/// with the same name.
const DEFAULT_NAME_PREFIX: &str = "Layout ";

/// A layout's identity: stable for the life of the file, never reused.
///
/// An id and not a position, so the active layout survives a delete of the
/// one before it, and a control-plane client that named a layout keeps
/// naming the same one after a reorder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct LayoutId(pub u64);

/// Why a layout edit was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LayoutError {
    /// [`MAX_LAYOUTS`] already exist.
    #[error("the workspace already holds the most layouts it can")]
    TooMany,
    /// No layout has that id.
    #[error("no layout has that id")]
    Unknown,
    /// The last layout cannot be deleted: a strip with no tab has nothing to
    /// show and nowhere to put an indicator.
    #[error("the last layout cannot be deleted")]
    Last,
    /// Another layout already has that name.
    #[error("another layout already has that name")]
    Duplicate,
    /// Nothing was left of the name once it was cleaned.
    #[error("a layout needs a name")]
    Empty,
    /// A drawing gesture is in flight; the indicator bands it addresses cannot
    /// be swapped under it.
    #[error("finish the drawing gesture before switching layouts")]
    GestureInFlight,
}

/// One anchor, as the file keeps it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedPoint {
    /// Market time, the anchor that survives a re-cut. `None` for an anchor
    /// placed past the end of the series, which only the bar offset locates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_ms: Option<i64>,
    /// `time_ms` was projected past the newest bar of a chart that does not
    /// cut by time, from the mean duration of the bars before it: written
    /// only when set, so a file from before the flag saves back unchanged.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub time_projected: bool,
    pub price: f64,
    /// The bar offset the anchor had when it was saved. Re-derived from the
    /// time on load whenever the series reaches it; kept for the case above.
    pub bar: f64,
}

/// The value axis a drawing was placed against, in the file's words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "axis")]
pub enum SavedBand {
    Price,
    Indicator { kind: String, ordinal: u8 },
    AllBands,
}

/// Who placed a drawing, when it was not the trader.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedAuthor {
    pub actor_kind: String,
    pub client_name: String,
}

/// One drawing, as the file keeps it.
///
/// Every field the chart needs to rebuild the object, and nothing the chart
/// derives: `off_series` is re-derived from the series on load, and the
/// undo history does not travel — a launch starts with nothing to undo.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedDrawing {
    /// Absent on legacy marks; never inferred from a local drawing id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub durable_identity: Option<crate::drawing_identity::DurableDrawingRef>,
    /// The id the drawing had on its pane, kept so it comes back under the
    /// same one: a strategy armed on a region and an annotation an agent
    /// placed both name their object by id. Absent in files written before
    /// ids travelled; such an entry takes a fresh id on load.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<u64>,
    /// The tool id (the drawing catalog ID). An id this build does not know
    /// keeps the entry in the file and draws nothing, so a file from a newer
    /// build never loses a mark to an older one.
    pub tool: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<SavedAuthor>,
    pub points: Vec<SavedPoint>,
    pub band: SavedBand,
    /// RGBA channels.
    pub color: [u8; 4],
    pub width_px: f64,
    pub fill_alpha: u8,
    /// The look is the tool's factory look, worn in the factory ink of the
    /// ground of the pane it sits on. Absent is a saved or the trader's own
    /// look, which a mark from before the flag keeps, so nothing repaints it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub follows_ground: bool,
    #[serde(default)]
    pub locked: bool,
    #[serde(default)]
    pub hidden: bool,
    /// This object's own OHLC magnet, on top of the rail's. Written only
    /// when on, so a document from before the flag saves back unchanged.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub magnet: bool,
    /// "Show on all timeframes": charts holding the same market, workspace
    /// and named-layout scope show it at any bars, using market time and price.
    #[serde(default)]
    pub shared: bool,
    /// The strip layout it belongs to: the one the chart it was drawn on, or
    /// turned on all timeframes on, showed (a pane's own copy counts as the
    /// strip layout it came from). Absent on a mark from before layouts were
    /// recorded, which shows on every chart of its market as it always has,
    /// and on such a mark written back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<LayoutId>,
    /// "All windows": every chart of its market shows it, whatever layout it
    /// shows. Lent by its own layout's charts, never copied into another's.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub all_windows: bool,
    /// The tool's own state, as its preset export writes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload: Option<toml::Value>,
    /// The words of a text note. Content, not configuration, so it is not in
    /// the preset export above — a preset is a look, and this is what the
    /// trader wrote.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Where a migration found this entry. Absent on anything drawn since.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<SavedOrigin>,
    /// The bar rule a mark kept to its chart was written at (`time:15m`): it
    /// shows only on a chart cut that way. Absent on a mark shown on all
    /// timeframes, and on one written before marks were pinned, which shows
    /// at every bar rule of its chart as it always has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bars: Option<String>,
}

impl SavedDrawing {
    /// Kept once for its market and shown at every bar rule: shared, and
    /// dated at every anchor, because market time is the only coordinate two
    /// cuts of one tape agree on.
    #[must_use]
    pub fn all_timeframes(&self) -> bool {
        self.shared
            && !self.points.is_empty()
            && self.points.iter().all(|point| point.time_ms.is_some())
    }

    /// The test fixture: a horizontal line at `price`, dated at 1 000 ms on
    /// bar 3, every optional field absent. Tests override fields with struct
    /// update instead of writing the whole record.
    #[cfg(any(test, feature = "test-support"))]
    #[must_use]
    pub fn level(price: f64) -> Self {
        Self {
            durable_identity: None,
            id: None,
            tool: "horizontal-line".to_owned(),
            name: None,
            author: None,
            points: vec![SavedPoint {
                time_ms: Some(1_000),
                time_projected: false,
                price,
                bar: 3.0,
            }],
            band: SavedBand::Price,
            color: [255, 200, 0, 255],
            width_px: 1.5,
            fill_alpha: 0,
            follows_ground: false,
            locked: false,
            hidden: false,
            magnet: false,
            shared: false,
            layout: None,
            all_windows: false,
            payload: None,
            text: None,
            origin: None,
            bars: None,
        }
    }
}

/// The layout, contract and pane a migrated drawing was kept under.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedOrigin {
    pub layout: String,
    pub feed: String,
    pub symbol: String,
    pub pane: usize,
    /// The id it had there; the market store may have had to renumber it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<u64>,
    /// Its tool and anchors as they were there, hashed: ids are local counters,
    /// so another export can reuse one for a different mark.
    #[serde(default)]
    pub fingerprint: u32,
}

impl SavedOrigin {
    /// The words a list shows for it.
    #[must_use]
    pub fn label(&self) -> String {
        format!("from {} · {}", self.layout, self.symbol)
    }
}

/// A drawing set as layouts kept them before the market store: read from old
/// files and old exports, never written by this build's own edits.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct DrawingSet {
    feed: String,
    symbol: String,
    pane: usize,
    #[serde(default)]
    items: Vec<SavedDrawing>,
}

/// One legacy set on its way out of a layout, named after it.
#[derive(Debug, Clone, PartialEq)]
pub struct LegacyDrawings {
    pub layout: String,
    pub feed: String,
    pub symbol: String,
    pub pane: usize,
    pub items: Vec<SavedDrawing>,
}

/// One named layout: the indicators a pane shows while on it. Drawings belong
/// to scoped market documents ([`crate::market_settings`]); `drawings` holds what an
/// old file brought, until [`LayoutBook::take_legacy_drawings`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChartLayout {
    pub id: LayoutId,
    pub name: String,
    /// The strip layout a pane's own copy came from; `None` on a strip layout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    origin: Option<LayoutId>,
    /// The indicator set every pane shows while this layout is active, in
    /// display order.
    #[serde(default)]
    pub indicators: Vec<SavedIndicator>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    drawings: Vec<DrawingSet>,
}

/// Every layout of the workspace, and which one is active.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayoutBook {
    version: u32,
    active: LayoutId,
    /// Source of ids: only ever grows, so a deleted layout's id is never
    /// reborn as another layout.
    next_id: u64,
    /// Defaulted so a file from an unknown version is refused for its
    /// version, the reason a reader can act on, rather than for a shape
    /// that version may not even have.
    #[serde(default)]
    layouts: Vec<ChartLayout>,
    /// Each tab's own copy of a strip layout's set, shared by the tab's panes
    /// on that layout: never on the strip and never counted against it. A tab
    /// that shared a strip layout with another would reach it with every edit;
    /// see `crate::workspace_recipe`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    private: Vec<ChartLayout>,
}

impl Default for LayoutBook {
    fn default() -> Self {
        Self::starter(Vec::new())
    }
}

impl LayoutBook {
    /// One layout called `Layout 1`, holding `indicators` — the book a
    /// cockpit opens with the first time, and the one an old
    /// `indicators-state.toml` migrates into.
    #[must_use]
    pub fn starter(indicators: Vec<SavedIndicator>) -> Self {
        let id = LayoutId(1);
        Self {
            version: FORMAT_VERSION,
            active: id,
            next_id: 2,
            layouts: vec![ChartLayout {
                id,
                name: format!("{DEFAULT_NAME_PREFIX}1"),
                indicators,
                origin: None,
                drawings: Vec::new(),
            }],
            private: Vec::new(),
        }
    }

    /// Whether an old file left drawings in any layout.
    #[must_use]
    pub fn has_legacy_drawings(&self) -> bool {
        self.layouts
            .iter()
            .any(|layout| !layout.drawings.is_empty())
    }

    /// Take every drawing an old file left in the layouts, in strip and file
    /// order, each set named after its layout.
    pub fn take_legacy_drawings(&mut self) -> Vec<LegacyDrawings> {
        let mut taken = Vec::new();
        for layout in &mut self.layouts {
            for set in std::mem::take(&mut layout.drawings) {
                taken.push(LegacyDrawings {
                    layout: layout.name.clone(),
                    feed: set.feed,
                    symbol: set.symbol,
                    pane: set.pane,
                    items: set.items,
                });
            }
        }
        taken
    }

    /// Every layout, in strip order.
    #[must_use]
    pub fn layouts(&self) -> &[ChartLayout] {
        &self.layouts
    }

    /// The active layout's id.
    #[must_use]
    pub fn active_id(&self) -> LayoutId {
        self.active
    }

    /// The active layout's position in the strip.
    #[must_use]
    pub fn active_index(&self) -> usize {
        self.index_of(self.active).unwrap_or(0)
    }

    /// The active layout.
    #[must_use]
    pub fn active(&self) -> &ChartLayout {
        &self.layouts[self.active_index()]
    }

    /// See [`Self::active`].
    pub fn active_mut(&mut self) -> &mut ChartLayout {
        let index = self.active_index();
        &mut self.layouts[index]
    }

    /// The layout with `id`.
    #[must_use]
    pub fn get(&self, id: LayoutId) -> Option<&ChartLayout> {
        self.layouts
            .iter()
            .chain(&self.private)
            .find(|layout| layout.id == id)
    }

    /// See [`Self::get`].
    pub fn get_mut(&mut self, id: LayoutId) -> Option<&mut ChartLayout> {
        self.layouts
            .iter_mut()
            .chain(&mut self.private)
            .find(|layout| layout.id == id)
    }

    /// Store each script under the name `current` gives its saved one, a
    /// tab's own copies included.
    pub fn rename_scripts(&mut self, current: impl Fn(&str) -> &str) {
        let layouts = self.layouts.iter_mut().chain(&mut self.private);
        for entry in layouts.flat_map(|layout| &mut layout.indicators) {
            entry.kind.rename_script(&current);
        }
    }

    /// Every saved entry of library script `name`, a tab's own copies
    /// included.
    pub fn script_entries_mut<'a>(
        &'a mut self,
        name: &'a str,
    ) -> impl Iterator<Item = &'a mut SavedIndicator> + 'a {
        let layouts = self.layouts.iter_mut().chain(&mut self.private);
        let entries = layouts.flat_map(|layout| &mut layout.indicators);
        entries.filter(move |entry| entry.kind.is_script(name))
    }

    /// Whether `id` is a tab's own copy rather than a strip layout.
    #[must_use]
    pub fn is_private(&self, id: LayoutId) -> bool {
        self.private.iter().any(|layout| layout.id == id)
    }

    /// The strip layout `id` was copied from, kept after that layout is
    /// deleted; `id` itself for a strip layout.
    #[must_use]
    pub fn origin_of(&self, id: LayoutId) -> LayoutId {
        self.get(id).and_then(|layout| layout.origin).unwrap_or(id)
    }

    /// A new private copy of `of`, remembering the strip layout it came from.
    pub fn make_private_copy(&mut self, of: LayoutId) -> Option<LayoutId> {
        let source = self.get(of)?;
        let id = LayoutId(self.next_id);
        let copy = ChartLayout {
            id,
            name: source.name.clone(),
            origin: Some(source.origin.unwrap_or(of)),
            indicators: source.indicators.clone(),
            drawings: Vec::new(),
        };
        self.next_id += 1;
        self.private.push(copy);
        Some(id)
    }

    /// A private copy is gone with the last pane on it.
    pub fn remove_private(&mut self, id: LayoutId) {
        self.private.retain(|layout| layout.id != id);
    }

    /// Keep only the private copies `keep` names. Answers whether any went.
    pub fn retain_private(&mut self, keep: impl Fn(LayoutId) -> bool) -> bool {
        let before = self.private.len();
        self.private.retain(|layout| keep(layout.id));
        self.private.len() != before
    }

    /// The strip layout with `id`: what a strip row or a control call may
    /// name. A pane's own copy is no strip layout, so another pane's is refused.
    #[must_use]
    pub fn on_strip(&self, id: LayoutId) -> Option<&ChartLayout> {
        self.layouts.iter().find(|layout| layout.id == id)
    }

    /// The layout the strip lights for `id`: a copy's origin, or the active
    /// layout once that origin was deleted.
    #[must_use]
    pub fn strip_layout(&self, id: LayoutId) -> LayoutId {
        match self.get(id).and_then(|layout| layout.origin) {
            Some(origin) if self.index_of(origin).is_some() => origin,
            Some(_) => self.active,
            None => id,
        }
    }

    /// Where `id` sits in the strip.
    #[must_use]
    pub fn index_of(&self, id: LayoutId) -> Option<usize> {
        self.layouts.iter().position(|layout| layout.id == id)
    }

    /// The layout at strip position `index`.
    #[must_use]
    pub fn at(&self, index: usize) -> Option<&ChartLayout> {
        self.layouts.get(index)
    }

    /// The layout called `name`, compared as [`clean_name`] leaves it.
    #[must_use]
    pub fn by_name(&self, name: &str) -> Option<&ChartLayout> {
        let wanted = clean_name(name)?;
        self.layouts.iter().find(|layout| layout.name == wanted)
    }

    /// Make `id` the active layout. Returns whether it changed.
    pub fn switch(&mut self, id: LayoutId) -> Result<bool, LayoutError> {
        if self.on_strip(id).is_none() {
            return Err(LayoutError::Unknown);
        }
        let changed = self.active != id;
        self.active = id;
        Ok(changed)
    }

    /// Add a layout, empty, after the others. `None` names it `Layout N` for
    /// the first free `N`.
    pub fn create(&mut self, name: Option<&str>) -> Result<LayoutId, LayoutError> {
        if self.layouts.len() >= MAX_LAYOUTS {
            return Err(LayoutError::TooMany);
        }
        let name = match name {
            Some(name) => {
                let name = clean_name(name).ok_or(LayoutError::Empty)?;
                if self.by_name(&name).is_some() {
                    return Err(LayoutError::Duplicate);
                }
                name
            }
            None => self.free_default_name(),
        };
        let id = LayoutId(self.next_id);
        self.next_id += 1;
        self.layouts.push(ChartLayout {
            id,
            name,
            indicators: Vec::new(),
            origin: None,
            drawings: Vec::new(),
        });
        Ok(id)
    }

    /// A generic strip entry whose workspace-local copy will start empty.
    pub fn workspace_starter(&mut self) -> Result<LayoutId, LayoutError> {
        if self.by_name("Layout 1").is_none() {
            return self.create(None);
        }
        if let Some(layout) = self
            .layouts
            .iter()
            .filter(|layout| {
                layout.origin.is_none()
                    && layout.indicators.is_empty()
                    && layout.drawings.is_empty()
                    && layout
                        .name
                        .strip_prefix(DEFAULT_NAME_PREFIX)
                        .is_some_and(|tail| tail.parse::<u32>().is_ok_and(|n| n > 0))
            })
            .min_by_key(|layout| {
                layout.name[DEFAULT_NAME_PREFIX.len()..]
                    .parse::<u32>()
                    .unwrap_or(u32::MAX)
            })
        {
            return Ok(layout.id);
        }
        self.create(None)
    }

    /// Rename `id`. Saving the same name is not a change and not an error.
    pub fn rename(&mut self, id: LayoutId, name: &str) -> Result<bool, LayoutError> {
        let name = clean_name(name).ok_or(LayoutError::Empty)?;
        let index = self.index_of(id).ok_or(LayoutError::Unknown)?;
        if self.layouts[index].name == name {
            return Ok(false);
        }
        if self.by_name(&name).is_some() {
            return Err(LayoutError::Duplicate);
        }
        self.layouts[index].name = name;
        Ok(true)
    }

    /// Remove `id`. The active layout, deleted, hands over to its neighbour
    /// on the left — the tab a trader's eye lands on when one closes — or
    /// the first when it was the first.
    pub fn delete(&mut self, id: LayoutId) -> Result<(), LayoutError> {
        let index = self.index_of(id).ok_or(LayoutError::Unknown)?;
        if self.layouts.len() == 1 {
            return Err(LayoutError::Last);
        }
        self.layouts.remove(index);
        if self.active == id {
            self.active = self.layouts[index.saturating_sub(1)].id;
        }
        Ok(())
    }

    fn free_default_name(&self) -> String {
        (1..)
            .map(|n| format!("{DEFAULT_NAME_PREFIX}{n}"))
            .find(|candidate| self.layouts.iter().all(|layout| layout.name != *candidate))
            .invariant("the naturals are not exhausted")
    }
}

/// Clean up a name typed into the strip: trimmed, whitespace collapsed,
/// truncated at [`MAX_LAYOUT_NAME`]. `None` when nothing is left.
#[must_use]
pub fn clean_name(name: &str) -> Option<String> {
    let collapsed = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return None;
    }
    Some(collapsed.chars().take(MAX_LAYOUT_NAME).collect())
}

/// Why a layouts file was refused; its `Display` is the sentence a reader sees.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ParseError {
    /// Not TOML of the layouts shape.
    #[error("{0}")]
    Malformed(String),
    /// A format version this build does not read.
    #[error("layouts format version {0} (this build reads {ver})", ver = FORMAT_VERSION)]
    Version(u32),
    /// No layout at all.
    #[error("a layouts file holds at least one layout")]
    Empty,
    /// The active id names no layout in the file.
    #[error("the active layout is not in the file")]
    MissingActive,
    /// A layout id at or past the file's id counter.
    #[error("a layout id is past the file's id counter")]
    IdPastCounter,
}

pub fn parse(text: &str) -> Result<LayoutBook, ParseError> {
    let book: LayoutBook =
        toml::from_str(text).map_err(|error| ParseError::Malformed(error.to_string()))?;
    if book.version != FORMAT_VERSION {
        return Err(ParseError::Version(book.version));
    }
    if book.layouts.is_empty() {
        return Err(ParseError::Empty);
    }
    if book.on_strip(book.active).is_none() {
        return Err(ParseError::MissingActive);
    }
    if book
        .layouts
        .iter()
        .chain(&book.private)
        .any(|layout| layout.id.0 >= book.next_id)
    {
        return Err(ParseError::IdPastCounter);
    }
    Ok(book)
}

#[cfg(test)]
mod tests;
