//! Atomic drag policy in desktop physical pixels, independent of native UI.
use super::{
    TabId,
    windows::{TabDrag, TransferTarget, WindowId},
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}
impl Point {
    /// Both inputs use the viewport's full logical scale, including zoom.
    pub fn physical(origin: Self, local: Self, pixels_per_point: f32) -> Self {
        Self {
            x: (origin.x + local.x) * pixels_per_point,
            y: (origin.y + local.y) * pixels_per_point,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub min: Point,
    pub max: Point,
}
impl Rect {
    pub fn contains(self, p: Point) -> bool {
        p.x >= self.min.x && p.x <= self.max.x && p.y >= self.min.y && p.y <= self.max.y
    }
}
#[derive(Clone, Debug)]
pub struct Strip {
    pub window: WindowId,
    pub bounds: Rect,
    /// Visible chips in presentation order; positions include hidden chips.
    pub chips: Vec<(TabId, usize, Rect)>,
    pub exclusions: Vec<Rect>,
    /// The complete title bar. Its Home/add/overflow/window controls cancel
    /// a drop instead of becoming detach destinations.
    pub chrome: Rect,
    pub order: Vec<TabId>,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drop {
    pub target: TransferTarget,
    pub position: usize,
    /// Desktop physical pixels, translated back by the painting adapter.
    pub marker_x: Option<f32>,
    pub eligible: bool,
}

/// The native adapter either identified the exposed same-process window,
/// identified desktop/foreign content, or cannot resolve native z-order.
pub enum Exposure {
    Native(Option<WindowId>),
    Unavailable,
}

pub fn eligible_strips(
    drag: Option<TabDrag>,
    point: Point,
    strips: &[Strip],
    exposure: Exposure,
) -> Option<Vec<Strip>> {
    let target = match exposure {
        Exposure::Native(window) => window,
        Exposure::Unavailable => {
            let source = drag?.source();
            if strips
                .iter()
                .any(|strip| strip.window != source && strip.chrome.contains(point))
            {
                return None;
            }
            Some(source)
        }
    };
    Some(
        strips
            .iter()
            .filter(|strip| Some(strip.window) == target)
            .cloned()
            .collect(),
    )
}

/// Opaque ownership token stays unchanged until release. Escape consumes it.
#[derive(Default)]
pub struct Gesture {
    drag: Option<TabDrag>,
    cancelled: bool,
    reveal: Option<(WindowId, usize)>,
    hover_ticks: u32,
}
impl Gesture {
    pub fn begin(&mut self, drag: TabDrag) {
        self.drag = Some(drag);
        self.cancelled = false;
    }
    pub fn active(&self) -> Option<TabDrag> {
        self.drag
    }
    pub fn cancel(&mut self) {
        self.cancelled |= self.drag.is_some();
        self.drag = None;
        self.reveal = None;
        self.hover_ticks = 0;
    }
    pub fn cancelled(&self) -> bool {
        self.cancelled
    }
    pub fn reveal(&self, window: WindowId) -> Option<usize> {
        self.reveal
            .filter(|(id, _)| *id == window)
            .map(|(_, index)| index)
    }
    /// Twelve process frames at a strip edge reveal the next hidden market.
    /// No clock or native input enters the ordering policy.
    pub fn hover(&mut self, point: Point, strips: &[Strip]) {
        if self.drag.is_none() {
            return;
        }
        let Some(strip) = strips.iter().find(|strip| strip.bounds.contains(point)) else {
            self.hover_ticks = 0;
            return;
        };
        let (Some(first), Some(last)) = (strip.chips.first(), strip.chips.last()) else {
            return;
        };
        let edge = (strip.bounds.max.x - strip.bounds.min.x) * 0.15;
        let next = if point.x < first.2.min.x + edge && first.1 > 0 {
            Some(first.1 - 1)
        } else if point.x > last.2.max.x - edge && last.1 + 1 < strip.order.len() {
            Some(last.1 + 1)
        } else {
            None
        };
        if let Some(next) = next {
            self.hover_ticks += 1;
            if self.hover_ticks >= 12 {
                self.reveal = Some((strip.window, next));
                self.hover_ticks = 0;
            }
        } else {
            self.hover_ticks = 0;
        }
    }
    pub fn release(
        &mut self,
        point: Point,
        strips: &[Strip],
        escape: bool,
    ) -> Option<(TabDrag, Drop)> {
        let drag = self.drag.take()?;
        self.cancelled = escape;
        self.reveal = None;
        (!escape).then(|| (drag, destination(drag, point, strips)))
    }
}

pub fn destination(drag: TabDrag, point: Point, strips: &[Strip]) -> Drop {
    let Some(strip) = strips.iter().find(|strip| strip.bounds.contains(point)) else {
        return Drop {
            target: TransferTarget::NewWindow,
            position: 0,
            marker_x: None,
            eligible: !strips.iter().any(|strip| strip.chrome.contains(point)),
        };
    };
    let source_index = strip.order.iter().position(|id| *id == drag.tab());
    let before = strip
        .chips
        .iter()
        .filter(|(id, _, _)| *id != drag.tab())
        .find(|(_, _, rect)| point.x < (rect.min.x + rect.max.x) * 0.5);
    let (position, marker_x) = if let Some((_, index, rect)) = before {
        (
            *index - usize::from(source_index.is_some_and(|source| source < *index)),
            rect.min.x,
        )
    } else if let Some((_, index, rect)) = strip
        .chips
        .iter()
        .rev()
        .find(|(id, _, _)| *id != drag.tab())
    {
        (
            *index + 1 - usize::from(source_index.is_some_and(|source| source < *index)),
            rect.max.x,
        )
    } else {
        (0, strip.bounds.min.x)
    };
    let eligible = !strip.exclusions.iter().any(|rect| rect.contains(point));
    Drop {
        target: TransferTarget::Window(strip.window),
        position: position.min(strip.order.len() - usize::from(strip.window == drag.source())),
        marker_x: eligible.then_some(marker_x),
        eligible,
    }
}

#[cfg(test)]
#[path = "tab_drag_inline_tests.rs"]
mod tab_drag_inline_tests;

#[cfg(test)]
#[path = "tab_drag_tests.rs"]
mod tab_drag_tests;
