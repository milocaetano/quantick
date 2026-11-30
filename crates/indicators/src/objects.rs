//! Draw objects: lines, boxes and labels an indicator retains across bars.
//!
//! Coordinates are **bar index + price** only (`xloc.bar_time` is outside
//! the dialect); bar indices map 1:1 onto chart slots.
//!
//! Each indicator owns one [`ObjectStore`], capped at [`MAX_OBJECTS_PER_KIND`]
//! per kind, so cloning it for a preview snapshot stays cheap. A preview's
//! objects reach the renderer as an [`ObjectSnapshot`].

use crate::output::Rgba8;

/// Hard cap per object kind per indicator (Pine's rule); creating the 501st
/// line garbage-collects the oldest.
pub const MAX_OBJECTS_PER_KIND: usize = 500;

/// The bar index of an object whose x coordinate is missing (`na`). Negative
/// so renderers drop it instead of drawing at bar zero; the y side is NaN.
pub const OFF_CHART_BAR: i64 = -1;

/// A straight segment between two (bar index, price) anchors.
#[derive(Debug, Clone, PartialEq)]
pub struct LineObj {
    pub x1: i64,
    pub y1: f64,
    pub x2: i64,
    pub y2: f64,
    pub color: Rgba8,
    /// Stroke width in points.
    pub width: f32,
}

/// An axis-aligned rectangle between two (bar index, price) corners.
#[derive(Debug, Clone, PartialEq)]
pub struct BoxObj {
    /// Bar index.
    pub left: i64,
    /// Price.
    pub top: f64,
    /// Bar index.
    pub right: i64,
    /// Price.
    pub bottom: f64,
    pub border_color: Rgba8,
    /// Fill color (transparent = no fill).
    pub bg_color: Rgba8,
    /// Border width in points.
    pub border_width: f32,
}

/// Where a label sits relative to its anchor price.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LabelStyle {
    /// Pointer below the anchor, text above (`label.style_label_up` — used
    /// at lows).
    Up,
    /// Pointer above the anchor, text below (`label.style_label_down` —
    /// used at highs).
    Down,
    /// Plain text centred on the anchor (`label.style_none`).
    None,
}

/// A text marker at one (bar index, price) anchor.
#[derive(Debug, Clone, PartialEq)]
pub struct LabelObj {
    /// Anchor bar index.
    pub x: i64,
    /// Anchor price.
    pub y: f64,
    pub text: String,
    /// Background color.
    pub color: Rgba8,
    pub text_color: Rgba8,
    pub style: LabelStyle,
}

/// Handle to one object in its indicator's store. Ids are never reused
/// within a store's lifetime, so a stale handle misses instead of mutating
/// a stranger.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ObjectId(pub u32);

/// The retained draw objects of one indicator. Every mutation bumps
/// `revision`, which tells the worker to re-publish the set.
#[derive(Debug, Clone, Default)]
pub struct ObjectStore {
    lines: Vec<(u32, LineObj)>,
    boxes: Vec<(u32, BoxObj)>,
    labels: Vec<(u32, LabelObj)>,
    next_id: u32,
    revision: u64,
}

impl ObjectStore {
    /// Build an immutable output projection from an authoritative external store.
    /// Records retain their creation order and identifiers; no mutation is replayed.
    ///
    /// # Panics
    /// Panics when a kind exceeds the native cap or an identifier is not allocated.
    #[must_use]
    pub fn from_records(
        lines: Vec<(u32, LineObj)>,
        boxes: Vec<(u32, BoxObj)>,
        labels: Vec<(u32, LabelObj)>,
        next_id: u32,
        revision: u64,
    ) -> Self {
        assert!(lines.len() <= MAX_OBJECTS_PER_KIND);
        assert!(boxes.len() <= MAX_OBJECTS_PER_KIND);
        assert!(labels.len() <= MAX_OBJECTS_PER_KIND);
        assert!(
            lines
                .iter()
                .map(|(id, _)| id)
                .chain(boxes.iter().map(|(id, _)| id))
                .chain(labels.iter().map(|(id, _)| id))
                .all(|id| *id < next_id)
        );
        Self {
            lines,
            boxes,
            labels,
            next_id,
            revision,
        }
    }

    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Monotone change counter (any create/set/delete bumps it).
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    fn allocate(&mut self) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        self.revision += 1;
        id
    }

    /// Create a line; the 501st collects the oldest.
    pub fn new_line(&mut self, line: LineObj) -> ObjectId {
        let id = self.allocate();
        self.lines.push((id, line));
        if self.lines.len() > MAX_OBJECTS_PER_KIND {
            self.lines.remove(0);
        }
        ObjectId(id)
    }

    /// Create a box; the 501st collects the oldest.
    pub fn new_box(&mut self, object: BoxObj) -> ObjectId {
        let id = self.allocate();
        self.boxes.push((id, object));
        if self.boxes.len() > MAX_OBJECTS_PER_KIND {
            self.boxes.remove(0);
        }
        ObjectId(id)
    }

    /// Create a label; the 501st collects the oldest.
    pub fn new_label(&mut self, label: LabelObj) -> ObjectId {
        let id = self.allocate();
        self.labels.push((id, label));
        if self.labels.len() > MAX_OBJECTS_PER_KIND {
            self.labels.remove(0);
        }
        ObjectId(id)
    }

    /// Mutable access for a `set_*` call; searches newest first. The revision
    /// moves only on a hit, so a handle the cap already collected does not
    /// make the worker republish the whole set every bar.
    pub fn line_mut(&mut self, id: ObjectId) -> Option<&mut LineObj> {
        let hit = self.lines.iter().rev().any(|(i, _)| *i == id.0);
        if !hit {
            return None;
        }
        self.revision += 1;
        self.lines
            .iter_mut()
            .rev()
            .find(|(i, _)| *i == id.0)
            .map(|(_, line)| line)
    }

    /// See [`line_mut`](Self::line_mut).
    pub fn box_mut(&mut self, id: ObjectId) -> Option<&mut BoxObj> {
        let hit = self.boxes.iter().rev().any(|(i, _)| *i == id.0);
        if !hit {
            return None;
        }
        self.revision += 1;
        self.boxes
            .iter_mut()
            .rev()
            .find(|(i, _)| *i == id.0)
            .map(|(_, object)| object)
    }

    /// See [`line_mut`](Self::line_mut).
    pub fn label_mut(&mut self, id: ObjectId) -> Option<&mut LabelObj> {
        let hit = self.labels.iter().rev().any(|(i, _)| *i == id.0);
        if !hit {
            return None;
        }
        self.revision += 1;
        self.labels
            .iter_mut()
            .rev()
            .find(|(i, _)| *i == id.0)
            .map(|(_, label)| label)
    }

    /// Delete a line (a stale id is a no-op, never a panic).
    pub fn delete_line(&mut self, id: ObjectId) {
        let before = self.lines.len();
        self.lines.retain(|(i, _)| *i != id.0);
        if self.lines.len() != before {
            self.revision += 1;
        }
    }

    pub fn delete_box(&mut self, id: ObjectId) {
        let before = self.boxes.len();
        self.boxes.retain(|(i, _)| *i != id.0);
        if self.boxes.len() != before {
            self.revision += 1;
        }
    }

    pub fn delete_label(&mut self, id: ObjectId) {
        let before = self.labels.len();
        self.labels.retain(|(i, _)| *i != id.0);
        if self.labels.len() != before {
            self.revision += 1;
        }
    }

    /// Drop everything (indicator reset).
    pub fn clear(&mut self) {
        self.lines.clear();
        self.boxes.clear();
        self.labels.clear();
        self.revision += 1;
    }

    /// Roll the store back to `previous` without rewinding the id counter:
    /// a `varip` handle survives a preview rollback and must never come to
    /// point at a different object.
    pub fn restore_from(&mut self, previous: Self) {
        let next_id = self.next_id.max(previous.next_id);
        *self = previous;
        self.next_id = next_id;
    }

    /// The renderable view of the store, creation order per kind.
    #[must_use]
    pub fn snapshot(&self) -> ObjectSnapshot {
        ObjectSnapshot {
            lines: self.lines.iter().map(|(_, l)| l.clone()).collect(),
            boxes: self.boxes.iter().map(|(_, b)| b.clone()).collect(),
            labels: self.labels.iter().map(|(_, l)| l.clone()).collect(),
        }
    }

    /// Object counts per kind: (lines, boxes, labels).
    #[must_use]
    pub fn counts(&self) -> (usize, usize, usize) {
        (self.lines.len(), self.boxes.len(), self.labels.len())
    }
}

/// What the renderer receives: plain object lists, no ids, oldest first.
/// A preview's set rides its [`PreviewFrame`](crate::PreviewFrame) and
/// replaces the committed view while the bar forms.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ObjectSnapshot {
    pub lines: Vec<LineObj>,
    pub boxes: Vec<BoxObj>,
    pub labels: Vec<LabelObj>,
}

impl ObjectSnapshot {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty() && self.boxes.is_empty() && self.labels.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(x: i64) -> LineObj {
        LineObj {
            x1: x,
            y1: 1.0,
            x2: x + 1,
            y2: 2.0,
            color: Rgba8::opaque(255, 255, 255),
            width: 1.0,
        }
    }

    #[test]
    fn create_mutate_delete_round_trip() {
        let mut store = ObjectStore::new();
        let id = store.new_line(line(0));
        store.line_mut(id).expect("exists").x2 = 42;
        assert_eq!(store.snapshot().lines[0].x2, 42);
        store.delete_line(id);
        assert!(store.snapshot().lines.is_empty());
        assert!(store.line_mut(id).is_none(), "stale ids miss, never panic");
    }

    #[test]
    fn the_cap_collects_the_oldest() {
        let mut store = ObjectStore::new();
        for i in 0..(MAX_OBJECTS_PER_KIND as i64 + 3) {
            store.new_line(line(i));
        }
        let snapshot = store.snapshot();
        assert_eq!(snapshot.lines.len(), MAX_OBJECTS_PER_KIND);
        assert_eq!(snapshot.lines[0].x1, 3, "the three oldest were collected");
    }

    #[test]
    fn every_mutation_bumps_the_revision() {
        let mut store = ObjectStore::new();
        let r0 = store.revision();
        let id = store.new_label(LabelObj {
            x: 0,
            y: 1.0,
            text: "HH".to_owned(),
            color: Rgba8::opaque(0, 0, 0),
            text_color: Rgba8::opaque(255, 255, 255),
            style: LabelStyle::Down,
        });
        let r1 = store.revision();
        assert!(r1 > r0);
        store.label_mut(id);
        assert!(store.revision() > r1);
    }

    #[test]
    fn clones_are_bounded_by_the_caps() {
        let mut store = ObjectStore::new();
        for i in 0..2_000 {
            store.new_line(line(i));
        }
        let clone = store.clone();
        assert_eq!(clone.counts().0, MAX_OBJECTS_PER_KIND);
    }
}
