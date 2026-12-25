//! Script drawings: the lines, boxes, texts and circles a script keeps by
//! key across bars (`draw.*`), and the count of what it was refused.
//!
//! A drawing sits at prices and at bars or instants, never at pixels. The
//! store keeps them in the order each key was first created; drawing a key
//! again updates it in place. Past [`MAX_DRAWINGS_PER_KIND`] of one kind a
//! new key is refused and counted, or, when the script asked for
//! [`AtLimit::ReplaceOldest`], the oldest of that kind goes and is counted.
//! Nothing is dropped without a count. A preview's drawings reach the
//! renderer as an [`ObjectSnapshot`].

use std::collections::BTreeMap;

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
    /// The oldest drawing of the kind goes, and is counted.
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
    /// Calls refused, and drawings replaced to make room, since the first bar.
    pub refused: u64,
}

/// One script's drawings. Every change bumps `revision`, which tells the
/// worker to publish the set again.
#[derive(Debug, Clone, Default)]
pub struct ObjectStore {
    /// By creation order.
    drawings: BTreeMap<u64, Drawing>,
    /// Each key's creation order.
    keys: BTreeMap<String, u64>,
    kept: BTreeMap<&'static str, usize>,
    next: u64,
    refused: u64,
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

    /// Keep `drawing` under its key: in place when the key exists, last
    /// otherwise. `false` when its kind is full and the store refuses.
    pub fn put(&mut self, drawing: Drawing) -> bool {
        let order = self.keys.get(&drawing.key).copied();
        let was = order.and_then(|order| self.drawings.get(&order));
        if was == Some(&drawing) {
            return true;
        }
        let same_kind = was.is_some_and(|was| was.kind == drawing.kind);
        if !same_kind && self.count(drawing.kind) >= MAX_DRAWINGS_PER_KIND {
            if self.at_limit == AtLimit::Refuse {
                self.refuse(1);
                return false;
            }
            self.remove_oldest(drawing.kind);
        }
        self.revision += 1;
        let order = order.unwrap_or_else(|| {
            let order = self.next;
            self.next += 1;
            self.keys.insert(drawing.key.clone(), order);
            order
        });
        *self.kept.entry(drawing.kind).or_default() += 1;
        if let Some(old) = self.drawings.insert(order, drawing) {
            self.uncount(old.kind);
        }
        true
    }

    /// Remove the drawing named `key`; an unknown key changes nothing.
    pub fn remove(&mut self, key: &str) {
        let Some(order) = self.keys.remove(key) else {
            return;
        };
        if let Some(old) = self.drawings.remove(&order) {
            self.uncount(old.kind);
        }
        self.revision += 1;
    }

    /// Remove every drawing; the refusal count stays.
    pub fn clear(&mut self) {
        if self.drawings.is_empty() {
            return;
        }
        self.drawings.clear();
        self.keys.clear();
        self.kept.clear();
        self.revision += 1;
    }

    /// Back to no bar: no drawing and nothing refused.
    pub fn reset(&mut self) {
        *self = Self {
            at_limit: self.at_limit,
            revision: self.revision + 1,
            ..Self::default()
        };
    }

    /// Count `calls` refused calls.
    pub fn refuse(&mut self, calls: u64) {
        if calls > 0 {
            self.refused = self.refused.saturating_add(calls);
            self.revision += 1;
        }
    }

    /// The counts `draw.status` reads.
    #[must_use]
    pub fn status(&self) -> DrawStatus {
        DrawStatus {
            kept: self.drawings.len(),
            limit: MAX_DRAWINGS_PER_KIND,
            refused: self.refused,
        }
    }

    /// Every drawing, oldest key first.
    pub fn drawings(&self) -> impl Iterator<Item = &Drawing> {
        self.drawings.values()
    }

    /// What the renderer receives.
    #[must_use]
    pub fn snapshot(&self) -> ObjectSnapshot {
        ObjectSnapshot {
            drawings: self.drawings.values().cloned().collect(),
            status: self.status(),
        }
    }

    fn count(&self, kind: &str) -> usize {
        self.kept.get(kind).copied().unwrap_or(0)
    }

    fn uncount(&mut self, kind: &'static str) {
        if let Some(count) = self.kept.get_mut(kind) {
            *count -= 1;
            if *count == 0 {
                self.kept.remove(kind);
            }
        }
    }

    fn remove_oldest(&mut self, kind: &str) {
        let oldest = (self.drawings.values())
            .find(|drawing| drawing.kind == kind)
            .map(|drawing| drawing.key.clone());
        if let Some(key) = oldest {
            self.remove(&key);
            self.refuse(1);
        }
    }
}

/// What the renderer receives: the drawings, oldest key first, and the
/// counts its badge shows. A preview's set rides its
/// [`PreviewFrame`](crate::PreviewFrame) and replaces the committed one while
/// the bar forms.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ObjectSnapshot {
    pub drawings: Vec<Drawing>,
    pub status: DrawStatus,
}

#[cfg(test)]
#[path = "objects_tests.rs"]
mod objects_tests;
