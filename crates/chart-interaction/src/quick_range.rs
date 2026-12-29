//! One temporary range and its feature-scoped commands.
//!
//! All coordinates, owner facts and revisions are supplied by the caller.
//! Updates allocate only to remember a tab's selection; drawing construction
//! happens only through effects.
//!
//! A range lives on one band: the value axis the press landed on, the
//! candles' price or one indicator pane's own values. The band rides the
//! range into its placement request, so the drawing it becomes lands where
//! it was measured and never reads a CVD value as a price.

use crate::drawing_model::{DrawingBand, PaneKey};
use std::collections::BTreeMap;

pub mod conversion_plan;

/// Why an action is off for a range on a band its tool cannot hold: a
/// volume profile is price, and a CVD range has none.
pub const PRICE_ONLY_REASON: &str = "range_band_price_only";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Profile,
    Retracement,
    Projection,
    /// A rectangle on the range's box corners.
    Rectangle,
    /// A trend line on the leg's two anchors.
    TrendLine,
    /// Horizontal lines at the box's top and bottom prices.
    Horizontal,
    /// The leg becomes a channel's base; the trader's next click sets its width.
    Channel,
    /// A long plan: the leg's start is the entry, its end the stop below or
    /// the target above; the other leg follows the ratio.
    LongPosition,
    /// A short plan, mirrored: the end is the stop above or the target below.
    ShortPosition,
}

impl Action {
    pub const ALL: [Self; 9] = [
        Self::Profile,
        Self::Retracement,
        Self::Projection,
        Self::Rectangle,
        Self::TrendLine,
        Self::Horizontal,
        Self::Channel,
        Self::LongPosition,
        Self::ShortPosition,
    ];

    /// This action's position in [`Action::ALL`]: its button's slot on the bar.
    pub fn index(self) -> usize {
        self as usize
    }

    /// The stable id the scene and the control plane name this button by.
    pub fn control_id(self) -> &'static str {
        match self {
            Self::Profile => "quick_range.fixed_range_profile",
            Self::Retracement => "quick_range.fib_retracement",
            Self::Projection => "quick_range.fib_projection",
            Self::Rectangle => "quick_range.rectangle",
            Self::TrendLine => "quick_range.trend_line",
            Self::Horizontal => "quick_range.horizontal_levels",
            Self::Channel => "quick_range.parallel_channel",
            Self::LongPosition => "quick_range.long_position",
            Self::ShortPosition => "quick_range.short_position",
        }
    }

    /// The button's hover text, and the label the scene reports for it.
    pub fn label(self) -> &'static str {
        match self {
            Self::Profile => "Fixed-range volume profile",
            Self::Retracement => "Fib retracement",
            Self::Projection => "Fib projection",
            Self::Rectangle => "Rectangle",
            Self::TrendLine => "Trend line",
            Self::Horizontal => "Horizontal lines at the range's high and low",
            Self::Channel => "Parallel channel - click to set its width",
            Self::LongPosition => "Long position - the range's start is the entry",
            Self::ShortPosition => "Short position - the range's start is the entry",
        }
    }

    /// The conversion leaves a pending placement for the trader's next click
    /// instead of a finished drawing.
    pub fn arms_placement(self) -> bool {
        self == Self::Channel
    }
}

/// A staged range as a harness asks for one:
/// `<active|ready|future>[@<indicator kind>[:<ordinal>]]`, `1` aliasing
/// `ready`. Without `@` the range is on the candles; the ordinal defaults
/// to 0.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DemoRequest {
    /// The drag is released, so the action bar shows.
    pub ready: bool,
    /// The leg ends past the newest bar.
    pub future: bool,
    pub band: DrawingBand,
}

impl DemoRequest {
    /// `None` for anything the grammar does not name.
    pub fn parse(value: &str) -> Option<Self> {
        let (mode, band) = match value.split_once('@') {
            Some((mode, band)) => (mode, Some(band)),
            None => (value, None),
        };
        let (ready, future) = match mode {
            "active" => (false, false),
            "1" | "ready" => (true, false),
            "future" => (true, true),
            _ => return None,
        };
        let band = match band.map(|band| band.split_once(':').unwrap_or((band, "0"))) {
            None => DrawingBand::Price,
            Some(("", _)) => return None,
            Some((kind, ordinal)) => DrawingBand::Indicator(PaneKey {
                kind: kind.into(),
                ordinal: ordinal.parse().ok()?,
            }),
        };
        Some(Self {
            ready,
            future,
            band,
        })
    }
}

/// The prices a horizontal conversion marks: the range's top, then its
/// bottom. A range with no height marks its one price once.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HorizontalLevels {
    prices: [f64; 2],
    len: usize,
}

impl HorizontalLevels {
    pub fn prices(&self) -> &[f64] {
        &self.prices[..self.len]
    }

    /// The same prices, by value.
    pub fn into_prices(self) -> impl Iterator<Item = f64> {
        self.prices.into_iter().take(self.len)
    }
}

pub fn horizontal_levels(anchors: [Anchor; 2]) -> HorizontalLevels {
    let [a, b] = anchors.map(|anchor| anchor.price);
    let (top, bottom) = if a >= b { (a, b) } else { (b, a) };
    HorizontalLevels {
        prices: [top, bottom],
        len: if top == bottom { 1 } else { 2 },
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Owner {
    pub tab: u64,
    pub pane: u64,
    pub layout: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RangeContext {
    pub owner: Owner,
    pub revision: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Anchor {
    pub bar: f32,
    pub price: f64,
    pub time_ms: Option<i64>,
}

impl Anchor {
    pub fn valid(self) -> bool {
        self.bar.is_finite() && self.bar >= 0.0 && self.price.is_finite()
    }
}

/// Physical input facts, independent of any drawing toolkit. This is the
/// history canvas, including empty projected space, excluding the live lane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GestureArea {
    pub min: [f32; 2],
    pub max: [f32; 2],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GestureEligibility {
    pub pointer_tool: bool,
    pub unoccluded: bool,
    pub area: GestureArea,
}

impl GestureEligibility {
    pub fn permits(self, position: [f32; 2]) -> bool {
        self.pointer_tool && self.unoccluded && self.area.accepts(position)
    }
}

impl GestureArea {
    pub fn accepts(self, at: [f32; 2]) -> bool {
        (0..2).all(|i| at[i].is_finite() && at[i] >= self.min[i] && at[i] <= self.max[i])
    }

    pub fn clamp(self, at: [f32; 2]) -> [f32; 2] {
        std::array::from_fn(|i| at[i].clamp(self.min[i], self.max[i].max(self.min[i])))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    pub pane: u64,
    pub drawing: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Dragging,
    Ready,
    Pending(u64),
    Stale,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RangeView {
    pub context: RangeContext,
    pub anchors: [Anchor; 2],
    pub phase: Phase,
}

impl RangeView {
    pub fn paintable(self) -> bool {
        self.phase != Phase::Stale
    }

    pub fn actionable(self) -> bool {
        self.phase == Phase::Ready
    }

    pub fn unavailable_reason(self) -> Option<&'static str> {
        match self.phase {
            Phase::Stale => Some("range_series_changed"),
            Phase::Pending(_) => Some("range_conversion_pending"),
            Phase::Dragging => Some("range_gesture_in_progress"),
            Phase::Ready => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlaceRequest {
    pub id: u64,
    pub action: Action,
    pub context: RangeContext,
    pub anchors: [Anchor; 2],
    /// The band the range was measured on: the drawing's value axis.
    pub band: DrawingBand,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Press {
        position: [f32; 2],
        anchor: Anchor,
        eligibility: GestureEligibility,
        /// The drawable band under the press. The caller resolves every later
        /// drag position through this same band; a range never crosses bands.
        band: DrawingBand,
    },
    Drag {
        position: [f32; 2],
        anchor: Anchor,
        threshold_px: f32,
        /// Shift is down: the far anchor holds the near anchor's price.
        level: bool,
    },
    Release,
    Dismiss,
    Convert(Action),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Reconcile,
    /// The owning pane is gone, or its tab left the front of its window.
    PaneRemoved(u64),
    /// The secondary button is up in the window showing this tab. A gesture
    /// still held there missed its release, as when its tab changed window.
    ButtonUp(u64),
    /// What `tab` has selected. Several windows each show a tab, so only the
    /// owning tab's own new selection releases the range.
    Selection {
        tab: u64,
        selected: Option<Selection>,
    },
    Completed(u64),
    Refused(u64),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    Place(PlaceRequest),
    ExplainRefusal,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Transition {
    /// The renderer may now construct the ruler's opening style/payload once.
    pub opened: bool,
    /// Whether a dismiss command consumed an interaction layer.
    pub consumed: bool,
    pub effect: Option<Effect>,
}

#[derive(Clone, Copy, Debug, Default)]
enum State {
    #[default]
    Idle,
    Pressed {
        context: RangeContext,
        position: [f32; 2],
        anchor: Anchor,
    },
    Selected(RangeView),
}

#[derive(Default)]
pub struct QuickRangeModel {
    state: State,
    /// The band of the current range; meaningful only while one is present.
    band: DrawingBand,
    next_request: u64,
    /// The last selection seen on each tab that has one.
    selections: BTreeMap<u64, Selection>,
}

impl QuickRangeModel {
    pub fn present(&self) -> bool {
        !matches!(self.state, State::Idle)
    }

    /// The band the current range was pressed on, while there is a range.
    pub fn band(&self) -> Option<&DrawingBand> {
        self.present().then_some(&self.band)
    }

    /// Why an action cannot run on the current range: its phase first, else
    /// [`PRICE_ONLY_REASON`] when the action's tool cannot hold the range's
    /// band, as `holds` judges it. `None` with no range, or when it can run.
    pub fn action_unavailable(
        &self,
        holds: impl FnOnce(&DrawingBand) -> bool,
    ) -> Option<&'static str> {
        let view = self.view()?;
        view.unavailable_reason()
            .or_else(|| (!holds(&self.band)).then_some(PRICE_ONLY_REASON))
    }

    pub fn context(&self) -> Option<RangeContext> {
        match self.state {
            State::Idle => None,
            State::Pressed { context, .. } => Some(context),
            State::Selected(view) => Some(view.context),
        }
    }

    /// A gesture is under the hand: pressed, or still dragging. A settled
    /// range, or a secondary press the model refused, is not.
    pub fn held(&self) -> bool {
        match self.state {
            State::Idle => false,
            State::Pressed { .. } => true,
            State::Selected(view) => view.phase == Phase::Dragging,
        }
    }

    fn near_anchor(&self) -> Option<Anchor> {
        match self.state {
            State::Idle => None,
            State::Pressed { anchor, .. } => Some(anchor),
            State::Selected(view) => Some(view.anchors[0]),
        }
    }

    pub fn view(&self) -> Option<RangeView> {
        match self.state {
            State::Selected(view) => Some(view),
            _ => None,
        }
    }

    /// Reconciliation runs before commands can expose a view or emit work.
    /// Input from a different pane cannot rewrite the owning pane's state.
    fn reconcile(&mut self, context: RangeContext) {
        let Some(current) = self.context() else {
            return;
        };
        if current.owner.tab != context.owner.tab || current.owner.pane != context.owner.pane {
            return;
        }
        if current.owner.layout != context.owner.layout {
            self.state = State::Idle;
        } else if current.revision != context.revision {
            match &mut self.state {
                State::Selected(view) => view.phase = Phase::Stale,
                _ => self.state = State::Idle,
            }
        }
    }

    pub fn update(&mut self, command: Command, context: RangeContext) -> Transition {
        self.reconcile(context);
        let mut result = Transition::default();
        match command {
            Command::Press {
                position,
                anchor,
                eligibility,
                band,
            } if eligibility.permits(position) && anchor.valid() => {
                self.state = State::Pressed {
                    context,
                    position,
                    anchor,
                };
                self.band = band;
            }
            Command::Drag {
                position,
                mut anchor,
                threshold_px,
                level,
            } if anchor.valid() && threshold_px.is_finite() && threshold_px >= 0.0 => {
                if let (true, Some(near)) = (level, self.near_anchor()) {
                    anchor.price = near.price;
                }
                match &mut self.state {
                    State::Pressed {
                        context: start_context,
                        position: start,
                        anchor: first,
                    } if *start_context == context => {
                        let distance = (position[0] - start[0]).hypot(position[1] - start[1]);
                        if distance.is_finite() && distance > threshold_px {
                            self.state = State::Selected(RangeView {
                                context,
                                anchors: [*first, anchor],
                                phase: Phase::Dragging,
                            });
                            result.opened = true;
                        }
                    }
                    State::Selected(view)
                        if view.context == context && view.phase == Phase::Dragging =>
                    {
                        view.anchors[1] = anchor;
                    }
                    _ => {}
                }
            }
            Command::Release => match &mut self.state {
                State::Pressed {
                    context: start_context,
                    ..
                } if *start_context == context => {
                    self.state = State::Idle;
                }
                State::Selected(view)
                    if view.context == context && view.phase == Phase::Dragging =>
                {
                    view.phase = Phase::Ready;
                }
                _ => {}
            },
            Command::Dismiss => {
                result.consumed = self.present();
                self.state = State::Idle;
            }
            Command::Convert(action) => {
                if let State::Selected(view) = &mut self.state
                    && view.context == context
                    && view.actionable()
                    && let Some(id) = self.next_request.checked_add(1)
                {
                    self.next_request = id;
                    result.effect = Some(Effect::Place(PlaceRequest {
                        id,
                        action,
                        context,
                        anchors: view.anchors,
                        band: self.band.clone(),
                    }));
                    view.phase = Phase::Pending(id);
                }
            }
            _ => {}
        }
        result
    }

    pub fn observe(&mut self, event: Event, context: RangeContext) -> Transition {
        self.reconcile(context);
        let mut result = Transition::default();
        match event {
            Event::PaneRemoved(pane) if self.context().is_some_and(|c| c.owner.pane == pane) => {
                self.state = State::Idle;
            }
            Event::ButtonUp(tab)
                if self.held() && self.context().is_some_and(|c| c.owner.tab == tab) =>
            {
                self.state = State::Idle;
            }
            Event::Selection { tab, selected } => {
                let before = match selected {
                    Some(now) => self.selections.insert(tab, now),
                    None => self.selections.remove(&tab),
                };
                if selected.is_some()
                    && selected != before
                    && self.context().is_some_and(|c| c.owner.tab == tab)
                {
                    self.state = State::Idle;
                }
            }
            Event::Completed(id) if self.view().is_some_and(|v| v.phase == Phase::Pending(id)) => {
                self.state = State::Idle;
            }
            Event::Refused(id) if self.view().is_some_and(|v| v.phase == Phase::Pending(id)) => {
                if let State::Selected(view) = &mut self.state {
                    view.phase = Phase::Ready;
                }
                result.effect = Some(Effect::ExplainRefusal);
            }
            _ => {}
        }
        result
    }
}
