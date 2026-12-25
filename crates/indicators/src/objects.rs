//! Script drawings: the lines, boxes, texts and circles a script keeps by
//! key across bars (`draw.*`), and the counts of what it was refused and
//! what was replaced to make room.
//!
//! A drawing sits at prices and at bars or instants, never at pixels. The
//! store keeps them in the order each key was first created; drawing a key
//! again updates it in place. Past [`MAX_DRAWINGS_PER_KIND`] of one kind a
//! new key is refused and counted, or, when the script asked for
//! [`AtLimit::ReplaceOldest`], the oldest of that kind goes and is counted
//! apart as replaced. Nothing is dropped without a count. A preview's
//! drawings are a layer over the committed store, never a copy of it, and
//! reach the renderer as an [`ObjectSnapshot`].

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::output::Rgba8;

/// The most drawings of one kind a script keeps.
pub const MAX_DRAWINGS_PER_KIND: usize = 500;
/// The most `draw.*` calls one bar makes; past it a call returns `false`.
pub const MAX_DRAW_CALLS_PER_BAR: usize = 64;
/// The longest text a drawing holds, in characters.
pub const MAX_TEXT_CHARS: usize = 200;
/// The longest key a script names a drawing by, in characters.
pub const MAX_KEY_CHARS: usize = 64;

/// Where a drawing shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Area {
    /// The candle side.
    Trail,
    /// The right-hand lane, at the instant of each point.
    Tape,
    Both,
}

impl Area {
    /// The name a script gives in `area`.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "trail" => Some(Self::Trail),
            "tape" => Some(Self::Tape),
            "both" => Some(Self::Both),
            _ => None,
        }
    }

    /// Whether the candle side shows it.
    #[must_use]
    pub fn on_trail(self) -> bool {
        matches!(self, Self::Trail | Self::Both)
    }
}

/// One point of a drawing: a price at a bar, fixed when the script drew it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Anchor {
    /// The bar's index, as the chart's slots count them.
    pub bar: i64,
    /// The instant the script named, or the bar's open when it named a bar.
    pub time: i64,
    pub price: f64,
}

/// How large a text draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextSize {
    Small,
    Normal,
    Large,
}

/// Where a text sits against its point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextAnchor {
    Above,
    Below,
    Center,
}

/// What a drawing draws. Sizes are in points.
#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    Line {
        from: Anchor,
        to: Anchor,
        color: Rgba8,
        width: f32,
        dashed: bool,
    },
    Box {
        from: Anchor,
        to: Anchor,
        border: Rgba8,
        fill: Rgba8,
    },
    Text {
        at: Anchor,
        text: String,
        color: Rgba8,
        size: TextSize,
        anchor: TextAnchor,
    },
    Circle {
        at: Anchor,
        radius: f32,
        color: Rgba8,
        filled: bool,
    },
}

/// One kept drawing.
#[derive(Debug, Clone, PartialEq)]
pub struct Drawing {
    /// The script's own name for it.
    pub key: String,
    /// The `draw.*` call that made it: what its limit counts.
    pub kind: &'static str,
    pub area: Area,
    pub shape: Shape,
}

/// What a new key does when its kind is full.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AtLimit {
    /// The call is refused and counted.
    #[default]
    Refuse,
    /// The oldest drawing of the kind goes, and is counted as replaced.
    ReplaceOldest,
}

impl AtLimit {
    /// The name a script gives in `drawings`.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "refuse" => Some(Self::Refuse),
            "replace_oldest" => Some(Self::ReplaceOldest),
            _ => None,
        }
    }
}

/// The counts `draw.status` reads and the chart's badge shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DrawStatus {
    /// Drawings kept, of every kind.
    pub kept: usize,
    /// The most of one kind.
    pub limit: usize,
    /// Calls refused since the first bar.
    pub refused: u64,
    /// Drawings removed to make room under [`AtLimit::ReplaceOldest`],
    /// since the first bar.
    pub replaced: u64,
}

/// Drawings by creation order, shared between the store and the snapshots
/// it hands out: a change after a snapshot copies them once.
type Shared = Arc<BTreeMap<u64, Drawing>>;

/// The calls [`script_drawings`](crate::script_drawings) makes, on the
/// committed store or on a preview's layer over it. [`Keep::put`] holds the
/// limit rule once for both.
pub(crate) trait Keep {
    fn at_limit(&self) -> AtLimit;
    /// The drawing named `key`, when it shows.
    fn drawing(&self, key: &str) -> Option<&Drawing>;
    /// How many of `kind` show.
    fn count(&self, kind: &str) -> usize;
    /// The key of the oldest drawing of `kind`.
    fn oldest(&self, kind: &str) -> Option<String>;
    /// Keep `drawing` under its key: in place when the key shows, last
    /// otherwise, with no limit checked.
    fn place(&mut self, drawing: Drawing);
    /// Remove the drawing named `key`; an unknown key changes nothing.
    fn remove(&mut self, key: &str);
    /// Remove every drawing; the counts stay.
    fn clear(&mut self);
    /// Count `calls` refused calls.
    fn refuse(&mut self, calls: u64);
    /// Count one drawing removed to make room.
    fn count_replaced(&mut self);

    /// Keep `drawing` under its key: in place when the key exists, last
    /// otherwise. `false` when its kind is full and the store refuses.
    fn put(&mut self, drawing: Drawing) -> bool {
        let was = self.drawing(&drawing.key);
        if was == Some(&drawing) {
            return true;
        }
        let same_kind = was.is_some_and(|was| was.kind == drawing.kind);
        if !same_kind && self.count(drawing.kind) >= MAX_DRAWINGS_PER_KIND {
            if self.at_limit() == AtLimit::Refuse {
                self.refuse(1);
                return false;
            }
            if let Some(key) = self.oldest(drawing.kind) {
                self.remove(&key);
                self.count_replaced();
            }
        }
        self.place(drawing);
        true
    }
}

/// One script's drawings. Every change bumps `revision`, which tells the
/// worker to publish the set again.
#[derive(Debug, Clone, Default)]
pub struct ObjectStore {
    drawings: Shared,
    /// Each key's creation order.
    keys: BTreeMap<String, u64>,
    kept: BTreeMap<&'static str, usize>,
    next: u64,
    refused: u64,
    replaced: u64,
    at_limit: AtLimit,
    revision: u64,
}

impl ObjectStore {
    #[must_use]
    pub fn new(at_limit: AtLimit) -> Self {
        Self {
            at_limit,
            ..Self::default()
        }
    }

    /// Monotone change counter.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Back to no bar: no drawing and nothing counted.
    pub fn reset(&mut self) {
        *self = Self {
            at_limit: self.at_limit,
            revision: self.revision + 1,
            ..Self::default()
        };
    }

    /// The counts `draw.status` reads.
    #[must_use]
    pub fn status(&self) -> DrawStatus {
        DrawStatus {
            kept: self.drawings.len(),
            limit: MAX_DRAWINGS_PER_KIND,
            refused: self.refused,
            replaced: self.replaced,
        }
    }

    /// Every drawing, oldest key first.
    pub fn drawings(&self) -> impl Iterator<Item = &Drawing> {
        self.drawings.values()
    }

    /// What the renderer receives; shares the drawings, copies none.
    #[must_use]
    pub fn snapshot(&self) -> ObjectSnapshot {
        ObjectSnapshot {
            committed: Arc::clone(&self.drawings),
            layer: Layer::default(),
            status: self.status(),
        }
    }

    /// A preview's changes, as a layer over this store, which it leaves
    /// untouched.
    pub(crate) fn preview(&self) -> Preview<'_> {
        Preview {
            base: self,
            layer: Layer {
                first_new: self.next,
                ..Layer::default()
            },
            keys: BTreeMap::new(),
            kept: self.kept.clone(),
            next: self.next,
            refused: self.refused,
            replaced: self.replaced,
        }
    }
}

impl Keep for ObjectStore {
    fn at_limit(&self) -> AtLimit {
        self.at_limit
    }

    fn drawing(&self, key: &str) -> Option<&Drawing> {
        self.drawings.get(self.keys.get(key)?)
    }

    fn count(&self, kind: &str) -> usize {
        self.kept.get(kind).copied().unwrap_or(0)
    }

    fn oldest(&self, kind: &str) -> Option<String> {
        oldest(self.drawings(), kind)
    }

    fn place(&mut self, drawing: Drawing) {
        self.revision += 1;
        let order = *self.keys.entry(drawing.key.clone()).or_insert_with(|| {
            self.next += 1;
            self.next - 1
        });
        *self.kept.entry(drawing.kind).or_default() += 1;
        if let Some(old) = Arc::make_mut(&mut self.drawings).insert(order, drawing) {
            uncount(&mut self.kept, old.kind);
        }
    }

    fn remove(&mut self, key: &str) {
        let Some(order) = self.keys.remove(key) else {
            return;
        };
        if let Some(old) = Arc::make_mut(&mut self.drawings).remove(&order) {
            uncount(&mut self.kept, old.kind);
        }
        self.revision += 1;
    }

    fn clear(&mut self) {
        if self.drawings.is_empty() {
            return;
        }
        self.drawings = Shared::default();
        self.keys.clear();
        self.kept.clear();
        self.revision += 1;
    }

    fn refuse(&mut self, calls: u64) {
        if calls > 0 {
            self.refused = self.refused.saturating_add(calls);
            self.revision += 1;
        }
    }

    fn count_replaced(&mut self) {
        self.replaced = self.replaced.saturating_add(1);
        self.revision += 1;
    }
}

/// What a preview changed over the committed drawings.
#[derive(Debug, Clone, Default)]
struct Layer {
    /// The preview cleared: no committed drawing shows.
    cleared: bool,
    /// Committed drawings the preview removed, by order.
    removed: BTreeSet<u64>,
    /// Drawings the preview put, by order: a committed one in place, a new
    /// one from `first_new` on.
    put: BTreeMap<u64, Drawing>,
    /// The first order the committed store had not given.
    first_new: u64,
}

impl Layer {
    /// The drawings that show over `committed`, oldest key first.
    fn over<'a>(
        &'a self,
        committed: &'a BTreeMap<u64, Drawing>,
    ) -> impl Iterator<Item = &'a Drawing> {
        let committed = (committed.iter())
            .filter(move |(order, _)| !self.cleared && !self.removed.contains(order))
            .map(move |(order, drawing)| self.put.get(order).unwrap_or(drawing));
        committed.chain(self.put.range(self.first_new..).map(|(_, drawing)| drawing))
    }
}

/// A preview's drawings: the committed store, read only, under the small
/// [`Layer`] of what the forming bar changed.
pub(crate) struct Preview<'a> {
    base: &'a ObjectStore,
    layer: Layer,
    /// Keys the preview made or removed: a new key's order, or `None` once
    /// removed.
    keys: BTreeMap<String, Option<u64>>,
    /// One entry per kind.
    kept: BTreeMap<&'static str, usize>,
    next: u64,
    refused: u64,
    replaced: u64,
}

impl Preview<'_> {
    fn order(&self, key: &str) -> Option<u64> {
        match self.keys.get(key) {
            Some(order) => *order,
            None if self.layer.cleared => None,
            None => self.base.keys.get(key).copied(),
        }
    }

    /// What the renderer receives: the committed drawings shared, the
    /// layer moved.
    #[must_use]
    pub(crate) fn snapshot(self) -> ObjectSnapshot {
        ObjectSnapshot {
            committed: Arc::clone(&self.base.drawings),
            status: DrawStatus {
                kept: self.kept.values().sum(),
                limit: MAX_DRAWINGS_PER_KIND,
                refused: self.refused,
                replaced: self.replaced,
            },
            layer: self.layer,
        }
    }
}

impl Keep for Preview<'_> {
    fn at_limit(&self) -> AtLimit {
        self.base.at_limit
    }

    fn drawing(&self, key: &str) -> Option<&Drawing> {
        let order = self.order(key)?;
        (self.layer.put.get(&order)).or_else(|| self.base.drawings.get(&order))
    }

    fn count(&self, kind: &str) -> usize {
        self.kept.get(kind).copied().unwrap_or(0)
    }

    fn oldest(&self, kind: &str) -> Option<String> {
        oldest(self.layer.over(&self.base.drawings), kind)
    }

    fn place(&mut self, drawing: Drawing) {
        if let Some(old) = self.drawing(&drawing.key).map(|old| old.kind) {
            uncount(&mut self.kept, old);
        }
        let order = self.order(&drawing.key).unwrap_or_else(|| {
            self.next += 1;
            self.keys.insert(drawing.key.clone(), Some(self.next - 1));
            self.next - 1
        });
        *self.kept.entry(drawing.kind).or_default() += 1;
        self.layer.put.insert(order, drawing);
    }

    fn remove(&mut self, key: &str) {
        let Some(kind) = self.drawing(key).map(|old| old.kind) else {
            return;
        };
        let Some(order) = self.order(key) else {
            return;
        };
        uncount(&mut self.kept, kind);
        self.keys.insert(key.to_owned(), None);
        self.layer.put.remove(&order);
        if order < self.layer.first_new {
            self.layer.removed.insert(order);
        }
    }

    fn clear(&mut self) {
        self.layer = Layer {
            cleared: true,
            first_new: self.layer.first_new,
            ..Layer::default()
        };
        self.keys.clear();
        self.kept.clear();
    }

    fn refuse(&mut self, calls: u64) {
        self.refused = self.refused.saturating_add(calls);
    }

    fn count_replaced(&mut self) {
        self.replaced = self.replaced.saturating_add(1);
    }
}

fn oldest<'a>(mut drawings: impl Iterator<Item = &'a Drawing>, kind: &str) -> Option<String> {
    (drawings.find(|drawing| drawing.kind == kind)).map(|drawing| drawing.key.clone())
}

fn uncount(kept: &mut BTreeMap<&'static str, usize>, kind: &'static str) {
    if let Some(count) = kept.get_mut(kind) {
        *count -= 1;
        if *count == 0 {
            kept.remove(kind);
        }
    }
}

/// What the renderer receives: the drawings, oldest key first, and the
/// counts its badge shows. A preview's set rides its
/// [`PreviewFrame`](crate::PreviewFrame) and replaces the committed one while
/// the bar forms; it shares the committed drawings and carries only what
/// the forming bar changed.
#[derive(Debug, Clone, Default)]
pub struct ObjectSnapshot {
    committed: Shared,
    layer: Layer,
    pub status: DrawStatus,
}

impl ObjectSnapshot {
    /// A set of `drawings`, oldest key first.
    #[must_use]
    pub fn new(drawings: Vec<Drawing>, status: DrawStatus) -> Self {
        Self {
            committed: Arc::new((0..).zip(drawings).collect()),
            layer: Layer::default(),
            status,
        }
    }

    /// Every drawing, oldest key first.
    pub fn drawings(&self) -> impl Iterator<Item = &Drawing> {
        self.layer.over(&self.committed)
    }
}

/// Two snapshots are equal when they show the same drawings and counts,
/// however they hold them.
impl PartialEq for ObjectSnapshot {
    fn eq(&self, other: &Self) -> bool {
        self.status == other.status && self.drawings().eq(other.drawings())
    }
}

#[cfg(test)]
#[path = "objects_tests.rs"]
mod objects_tests;
