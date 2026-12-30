//! The pointer on the chart: what it is over, and what a press does to it.
//!
//! One pass per frame decides the control under the pointer, its cursor and
//! the drag it may start or finish. It never draws: it hit-tests
//! [`super::geometry`], which the paint reads too. The host hands over
//! [`ChartFrame`] and a [`PriceAxis`] and gets back a [`ChartCommand`].

use quantick_engine::Side;
use quantick_trading::{Bracket, BracketTarget, EntryKind, OrderId, RejectReason};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;

use super::cmd::{CmdPreview, CmdPreviewForce, HeldKeys};
use super::geometry::{
    Bounds, CREATE_DECIDE_THRESHOLD_PX, LINE_GRAB_RADIUS_PX, Point, PriceAxis, TAG_BUTTON_PX,
    TAG_GAP_PX, bracket_handle_rect, clamp_tag_center, close_button_rect, tag_band, tag_row_hit,
};
use crate::PaperAccount;
use crate::account::Leg;
use crate::format::Prices;

/// Which simulated line the pointer is dragging.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum PaperDrag {
    #[default]
    None,
    /// Moving a protective leg that already exists.
    Leg { owner: BracketTarget, leg: Leg },
    /// Pulling a leg into existence, from its owner's line or its labelled handle.
    CreateLeg { owner: BracketTarget, leg: Leg },
    /// Repricing a working order.
    Order(OrderId),
    /// The press landed on a fully bracketed position's entry line: nothing moves
    /// (an average entry is history), but the chart must not pan under it.
    Blocked,
    /// The press landed on the position's entry line with a leg missing: the
    /// first committed pull decides which leg the drag creates (profit side →
    /// take profit, losing side → stop loss).
    CreatePending,
    /// Moving one rung of a resting entry's ladder. The rung belongs to the
    /// *order*'s copy; nothing is written back to the named strategy.
    Rung {
        order: OrderId,
        index: usize,
        leg: Leg,
    },
}

/// One frame's answer for one working order's in-plot tag: computed by the
/// input pass, read by the paint *and* by the press.
///
/// A shared **value**, not a shared formula: paint and press are handed
/// different pointers, so recomputing would let them disagree about a ✕.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpenTag {
    pub key: TagKey,
    /// The ✕ is painted, so a press may act on it; false while the order is
    /// dragged (a moving order offers no cancel).
    pub cancel: bool,
}

/// Whose tag an [`OpenTag`] opens: a working order's, or one leg of a bracket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TagKey {
    Order(OrderId),
    Leg(BracketTarget, Leg),
}

/// A painted overlay control: a tag's ✕ or a bracket handle, found from this
/// frame's own geometry, never from a cached rect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaperControl {
    /// ✕ on the position tag: exit at the next print.
    ClosePosition,
    /// ✕ on a protective leg's tag: clear that leg, keeping the other.
    ClearLeg { owner: BracketTarget, leg: Leg },
    /// ✕ on a working order's tag: cancel it.
    CancelOrder(OrderId),
    /// Labelled `SL`/`TP` handle beside a line that owns brackets: starts a create-drag.
    Handle { owner: BracketTarget, leg: Leg },
    /// ✕ on one rung of a resting entry's ladder: clear that rung's leg, leave
    /// the others alone, and drop a rung left with neither leg.
    ClearRung {
        order: OrderId,
        index: usize,
        leg: Leg,
    },
}

/// The next chart click places this entry (`Limit` or `Stop` only — a
/// market order needs no price and fires straight from its button).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArmedPlacement {
    pub side: Side,
    pub kind: EntryKind,
}

/// The cursor that announces what is under the pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorHint {
    /// A painted control, or anywhere a real aim is up.
    PointingHand,
    /// A line a drag moves.
    ResizeVertical,
}

/// What the window knows of a click beyond this frame's pointer.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ClickPass {
    /// The window's own pass count: a gap means the pane was off screen.
    pub pass: u64,
    /// Where the button last went down in this frame; the pointer may have
    /// moved on, or already let go.
    pub pressed_at: Option<Point>,
    /// The window has no focus, a quick range holds the hand, or within the
    /// frame it did what no click does.
    pub lost: bool,
    /// For the marks only: chrome floats here, or the press became a drag.
    pub barred: bool,
}

/// Everything the input pass needs from the frame, gathered by the host.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChartFrame {
    /// The pane this pass runs for, one address per pane of the desk's tab.
    pub pane: usize,
    /// The axis lent this frame is the tape's: the side under the pointer, or
    /// while the button is down the side it was pressed on.
    pub tape: bool,
    /// The candles' band, left of any tape lane. The tags, their ✕ and the
    /// bracket handles anchor in it while it has room ([`Self::tag_band`]);
    /// presses, grabs and the aim test against `aim_area`.
    pub chart: Bounds,
    /// Where the aim may live: `chart` plus any tape lane beside it (in tape
    /// only `chart` has no width).
    pub aim_area: Bounds,
    /// Where the pointer is; on the frame that lets the button go, where it did.
    pub pointer: Option<Point>,
    pub primary_pressed: bool,
    pub primary_down: bool,
    pub primary_released: bool,
    /// What tells an entry's click from any other press.
    pub click: ClickPass,
    /// The frame's held modifiers — what the cmd-trading gesture reads.
    pub keys: HeldKeys,
    /// Whether a drawing handle a press would grab, or a live quick range, holds
    /// the hand (the pane answers it). Only the aim yields: it is the *last*
    /// claimant on the canvas, and Shift also levels a channel corner.
    pub canvas_claimed: bool,
    /// Whether the pointer is on the pane's chrome, floating (`over_chrome`) or
    /// the canvas's own, modifier or not. No paper press starts there and no
    /// paper cursor shows; a drag already in the hand keeps running.
    pub on_chrome: bool,
    /// This frame's wheel travel over the chart, in pixels; the ruler spends it
    /// while the aim is up (`Gesture::scroll_consumed`).
    pub scroll_y: f32,
    /// The wheel was *pressed* this frame; with an aim up it puts the ruler away.
    pub middle_pressed: bool,
    /// Whether the paper layer is painted this frame; unpainted, it takes no press.
    pub layer_visible: bool,
}

impl ChartFrame {
    /// Where the tags and their controls anchor this frame, and what a
    /// capture's forced aim is measured across: see [`tag_band`].
    #[must_use]
    pub fn tag_band(&self) -> Bounds {
        tag_band(self.chart, self.aim_area)
    }
}

/// What a press asked of the account. The desk decides; the host carries it
/// out through the account's own funnel, like every other order.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ChartCommand {
    /// Exit the position at the next print.
    ClosePosition,
    /// Set (or, with `None`, clear) one leg of an owner's bracket.
    AmendLeg {
        owner: BracketTarget,
        leg: Leg,
        price: Option<Decimal>,
    },
    /// Set (or clear) one rung's leg of a resting ladder.
    AmendRung {
        order: OrderId,
        index: usize,
        leg: Leg,
        price: Option<Decimal>,
    },
    /// Cancel a working order.
    CancelOrder(OrderId),
    /// Reprice a working order.
    AmendOrder { id: OrderId, price: Decimal },
    /// Rest an entry at the aimed price, with the ticket's protection.
    PlaceResting {
        side: Side,
        kind: EntryKind,
        raw_price: f64,
    },
    /// The armed click: rest the armed entry at the clicked price, and
    /// disarm only if the venue took it.
    PlaceArmed {
        armed: ArmedPlacement,
        raw_price: f64,
    },
    /// The click sends nothing, and the trader is told why.
    Refuse(ClickRefusal),
    /// A click that never became a drag, on the position's line or a protective
    /// leg: flip every readout's leading figure between money and points.
    FlipPnl,
}

/// What one input pass decided: whether paper trading owns the gesture this
/// frame (no pan, no drawing selection under it), and the command, if any.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InputOutcome {
    pub owned: bool,
    pub command: Option<ChartCommand>,
}

impl InputOutcome {
    pub(super) fn claimed(command: Option<ChartCommand>) -> Self {
        Self {
            owned: true,
            command,
        }
    }
}

/// One line as this frame paints it: where it sits and the price it says.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShownLevel {
    /// The hand holds this line.
    pub held: bool,
    /// Where it paints: always [`Self::level`], so line and label never part.
    pub price: f64,
    /// The price it says: the drag snapped to a price the instrument can
    /// print once it is a pull, else its own level. What the trader sees
    /// moving is what the release will submit.
    pub level: Decimal,
    /// Dropped there, and not confirmed by the broker yet.
    pub changing: bool,
}

impl ShownLevel {
    /// The words of its tag, which say so while the broker has not confirmed it.
    #[must_use]
    pub fn told(&self, words: String) -> String {
        if self.changing {
            format!("{words} · changing…")
        } else {
            words
        }
    }
}

/// Where `line` was dropped, until the broker answers.
fn wanted_level(account: &PaperAccount, line: PaperDrag) -> Option<Decimal> {
    match line {
        PaperDrag::Order(id) => account.wanted_price(id),
        PaperDrag::Leg {
            owner: BracketTarget::Position,
            leg,
        } => leg.level(account.wanted_levels()),
        _ => None,
    }
}

/// Where the line of `order` rests on the chart.
fn order_level(account: &PaperAccount, order: &quantick_trading::Order) -> Option<Decimal> {
    wanted_level(account, PaperDrag::Order(order.id)).or(order.price)
}

/// Where the line of a leg of `bracket` rests on the chart, if there is one.
#[must_use]
pub fn leg_level(
    account: &PaperAccount,
    owner: BracketTarget,
    leg: Leg,
    bracket: Bracket,
) -> Option<Decimal> {
    wanted_level(account, PaperDrag::Leg { owner, leg }).or(leg.level(bracket))
}

/// The held key's aim: the raw price it stands at and the pointer that put
/// it there. Only that pointer's travel moves it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AimHold {
    /// The pane it stands over ([`ChartFrame::pane`]).
    pub pane: usize,
    /// The side whose axis priced it ([`ChartFrame::tape`]).
    pub tape: bool,
    pub hand: Point,
    pub price: f64,
    /// The market as the last pass read it, behind the label on screen, and as
    /// this one does.
    pub marks: [Option<Decimal>; 2],
    /// The last label this aim showed, before this pass's own.
    pub label: Option<CmdPreview>,
}

/// A press that may end as the click that sends an entry. The press alone
/// sends nothing: the same press may be the start of a pan.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EntryPress {
    /// The pane it went down on ([`ChartFrame::pane`]).
    pub pane: usize,
    /// The last pass that saw it held ([`ClickPass::pass`]).
    pub pass: u64,
    pub at: Point,
    /// What its click sends, whatever the market, the axis or a hand that
    /// trembles do before the release.
    pub entry: PressedEntry,
    /// The first thing that went against it: its click then sends nothing.
    pub refusal: Option<ClickRefusal>,
}

impl EntryPress {
    /// What its click asks for.
    pub(super) fn command(&self) -> Option<ChartCommand> {
        if let Some(refusal) = self.refusal {
            return Some(ChartCommand::Refuse(refusal));
        }
        let entry = self.entry;
        // The tick may have grown finer since: the price stays the one shown.
        let raw_price = entry.price.to_f64().unwrap_or(entry.raw_price);
        Some(match entry.armed {
            Some(armed) => ChartCommand::PlaceArmed { armed, raw_price },
            None => ChartCommand::PlaceResting {
                side: entry.side,
                kind: entry.kind?,
                raw_price,
            },
        })
    }
}

/// The entry a press went down on, as the label said it then.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PressedEntry {
    /// The armed ticket; `None` for the held key's aim.
    pub armed: Option<ArmedPlacement>,
    pub side: Side,
    /// `None` where nothing could rest at the press.
    pub kind: Option<EntryKind>,
    pub raw_price: f64,
    /// [`Self::raw_price`] on the tick, as the label says it.
    pub price: Decimal,
    /// `None` while the ticket has no size to send.
    pub quantity: Option<Decimal>,
    /// The stop and target the label last showed; the wheel may walk them while
    /// the button is down. An armed ticket has no label: they stay the press's.
    pub bracket: Option<Bracket>,
}

/// Why a finished click on an entry sends nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClickRefusal {
    /// The market stood on the price at the press.
    AtMarket(Decimal),
    /// The market reached the price before the release.
    Reached(Decimal),
    /// The armed entry could not rest at the pressed price.
    CannotRest(RejectReason),
    /// The size is no longer the one shown at the press.
    SizeChanged,
    /// The entry kind's setting no longer lets the pressed kind rest there.
    KindChanged,
    /// The stop or target is not the one last shown.
    ProtectionChanged,
    /// The whole click fitted in one frame, and no earlier label said its order.
    NotShown,
    /// The chart is not, or not for sure, on the account the line was taken on.
    OtherAccount,
}

impl std::fmt::Display for ClickRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::AtMarket(price) => write!(
                f,
                "nothing sent - the market is at {}, where no limit or stop can rest",
                Prices::default().order(*price)
            ),
            Self::Reached(price) => write!(
                f,
                "nothing sent - the market reached {} during the click",
                Prices::default().order(*price)
            ),
            Self::CannotRest(reason) => write!(f, "nothing sent - {reason}"),
            Self::SizeChanged => {
                write!(
                    f,
                    "nothing sent - the order's size changed during the click"
                )
            }
            Self::KindChanged => write!(
                f,
                "nothing sent - the order type setting changed during the click"
            ),
            Self::ProtectionChanged => write!(
                f,
                "nothing sent - the stop or target changed during the click"
            ),
            Self::NotShown => write!(f, "nothing sent - the label had not shown this order yet"),
            Self::OtherAccount => write!(
                f,
                "nothing sent - this chart is not on the account the line was taken on, or cannot read it: the line is where it was"
            ),
        }
    }
}

/// The chart gesture's per-frame state.
#[derive(Debug, Clone, PartialEq)]
pub struct Gesture {
    pub drag: PaperDrag,
    /// The raw price the hand has carried it to; only the hand's own travel
    /// changes it, never the axis moving under a still pointer.
    pub drag_price: Option<f64>,
    /// The pointer's row when the line in the hand last read it, in pixels.
    pub hand_y: Option<f32>,
    /// Where the press that took the line landed, in pixels; `None` once it is a
    /// drag. A release while it stands is a click, not a move.
    pub press_y: Option<f32>,
    /// Whether last frame's held keys were aiming. The release of the aim
    /// is what puts the ruler away: its distance was for that one trade.
    pub aim_held: bool,
    /// The held key's aim, while one stands over this pane.
    pub aim_hold: Option<AimHold>,
    /// The press on an entry that has not been let go yet.
    pub entry_press: Option<EntryPress>,
    /// This frame's cmd preview: input computes, paint reads.
    pub cmd_preview: Option<CmdPreview>,
    /// This frame's opened order tags: input computes, paint and press read.
    /// Empty on an ordinary frame, so it allocates nothing.
    pub open_tags: Vec<OpenTag>,
    /// Whether this frame paints the paper layer; the gate lives here so every
    /// reader honours it: an unpainted line offers no cursor, control or press.
    pub layer_visible: bool,
    /// Whether this frame's pointer is on the pane's chrome
    /// ([`ChartFrame::on_chrome`]), so the cursor honours it as the press does.
    pub on_chrome: bool,
    /// Harness override: paint the preview for this side, optionally at a
    /// stated x, with nobody at the keyboard (`QUANTICK_CMD_PREVIEW`).
    pub cmd_preview_force: Option<CmdPreviewForce>,
    /// Harness override: every resting order's tag opens, with nobody at
    /// the mouse (`QUANTICK_PAPER_ORDER_HOVER`).
    pub order_hover_force: bool,
    /// The working order hovered in the dock this frame; its chart line lifts.
    /// Cleared after the chart consumed it (the host's `settle` runs last).
    pub hovered_order: Option<OrderId>,
    /// Whether the ruler spent this frame's wheel travel, so zoom leaves it alone.
    pub scroll_consumed: bool,
    pub marks: super::mark_press::Marks,
}

impl Default for Gesture {
    fn default() -> Self {
        Self {
            drag: PaperDrag::None,
            drag_price: None,
            hand_y: None,
            press_y: None,
            aim_held: false,
            aim_hold: None,
            entry_press: None,
            cmd_preview: None,
            open_tags: Vec::new(),
            layer_visible: true,
            on_chrome: false,
            cmd_preview_force: None,
            order_hover_force: false,
            hovered_order: None,
            scroll_consumed: false,
            marks: Default::default(),
        }
    }
}

impl Gesture {
    /// Whether a chart gesture is in flight (a line dragged or a leg pulled).
    #[must_use]
    pub fn active(&self) -> bool {
        self.drag != PaperDrag::None
    }

    /// Drop the line in the hand without submitting it; answers whether
    /// there was one.
    pub fn drop_drag(&mut self) -> bool {
        self.drag_price = None;
        self.hand_y = None;
        self.press_y = None;
        std::mem::take(&mut self.drag) != PaperDrag::None
    }

    /// Whether a *real* aim is on screen: a held key's, not the capture hook's.
    #[must_use]
    pub fn real_aim(&self) -> bool {
        self.cmd_preview.is_some_and(|preview| !preview.forced)
    }

    /// What `line` (an order, a rung, or a leg as [`PaperDrag::Leg`]) resting at
    /// `level` shows this frame. A leg being created is held only while it does
    /// not exist yet; `None` for an absent leg with no hand on it.
    #[must_use]
    pub fn shown_level(
        &self,
        line: PaperDrag,
        level: Option<Decimal>,
        account: &PaperAccount,
    ) -> Option<ShownLevel> {
        let creating = matches!(
            (line, self.drag),
            (PaperDrag::Leg { owner, leg }, PaperDrag::CreateLeg { owner: held_owner, leg: held_leg })
                if (owner, leg) == (held_owner, held_leg)
        ) && level.is_none();
        let held = line != PaperDrag::None && (self.drag == line || creating);
        // Not yet a pull (`press_y`): the line rests at its own level.
        let carried = self
            .drag_price
            .filter(|_| held && (self.press_y.is_none() || level.is_none()));
        let wanted = wanted_level(account, line).filter(|_| carried.is_none());
        let level = (carried.map(|price| account.snap(price)))
            .or(wanted)
            .or(level)?;
        Some(ShownLevel {
            held,
            changing: wanted.is_some(),
            price: level.to_f64().unwrap_or_default(),
            level,
        })
    }

    /// This frame's answer for one tag, or `None` while it rests as a pill.
    #[must_use]
    pub fn open_tag(&self, key: TagKey) -> Option<OpenTag> {
        self.open_tags.iter().copied().find(|tag| tag.key == key)
    }

    /// Where `QUANTICK_PAPER_ORDER_HOVER` parks the hand a capture run lacks: on
    /// the first working order's line, in the tag column, since handles draw only
    /// where a pointer is. Only the input pane asks; it paints and never places.
    #[must_use]
    pub fn forced_hover_pointer(
        &self,
        account: &PaperAccount,
        chart: Bounds,
        tag_right: f32,
        axis: &dyn PriceAxis,
    ) -> Option<Point> {
        if !self.order_hover_force {
            return None;
        }
        // The first order whose line this pane can show: panes hold different
        // price ranges, and a hand parked off-range would be a hand on nothing.
        account
            .venue()
            .working_orders()
            .iter()
            .filter_map(|order| order.price)
            .map(|level| axis.y(level.to_f64().unwrap_or_default()))
            .find(|y| *y >= chart.top() && *y <= chart.bottom())
            .map(|y| Point::new(tag_right - TAG_GAP_PX - TAG_BUTTON_PX / 2.0, y))
    }

    /// The overlay control under the pointer, computed from this frame's axis
    /// and simulator state, never a cached rect (stale once a chart autoscales).
    /// Priority follows the draw stack: working orders, take profit, stop, the
    /// position's ✕, then the bracket handles. `chart` is the frame's tag band
    /// ([`ChartFrame::tag_band`]).
    #[must_use]
    pub fn control_at(
        &self,
        account: &PaperAccount,
        pointer: Point,
        chart: Bounds,
        axis: &dyn PriceAxis,
    ) -> Option<PaperControl> {
        let tag_right = chart.right();
        // A line outside the visible price range paints no tag, so it
        // offers no control either — same gate the paint applies.
        let visible_center = |price: Decimal| {
            let y = axis.y(price.to_f64().unwrap_or_default());
            (y >= chart.top() && y <= chart.bottom())
                .then(|| clamp_tag_center(y, chart.top(), chart.bottom()))
        };
        for order in account.venue().working_orders().iter().rev() {
            // A tag that paints no ✕ offers none: the press reads the value the
            // paint read.
            if let Some(level) = order_level(account, order)
                && let Some(center_y) = visible_center(level)
                && self
                    .open_tag(TagKey::Order(order.id))
                    .is_some_and(|tag| tag.cancel)
                && close_button_rect(tag_right, center_y).contains(pointer)
            {
                return Some(PaperControl::CancelOrder(order.id));
            }
        }
        // Legs and handles: working orders newest-first, matching the draw
        // stack, and the position last.
        for owner in account.bracket_owners() {
            let Some((side, reference, bracket, _)) = account.bracket_owner(owner) else {
                continue;
            };
            // A ladder offers no *whole-bracket* handle (one drag would replace
            // every rung); its rungs are reachable one at a time, tested below.
            if bracket.is_laddered() {
                if let BracketTarget::Order(id) = owner
                    && let Some(control) =
                        rung_control_at(id, bracket, pointer, tag_right, &visible_center)
                {
                    return Some(control);
                }
                continue;
            }
            let reference_center = visible_center(reference);
            for leg in [Leg::TakeProfit, Leg::StopLoss] {
                match leg_level(account, owner, leg, bracket) {
                    // A leg that exists offers its cross while its tag is open.
                    Some(level) => {
                        if let Some(center_y) = visible_center(level)
                            && self
                                .open_tag(TagKey::Leg(owner, leg))
                                .is_some_and(|tag| tag.cancel)
                            && close_button_rect(tag_right, center_y).contains(pointer)
                        {
                            return Some(PaperControl::ClearLeg { owner, leg });
                        }
                    }
                    // A leg that does not offers its handle, oriented as the paint
                    // does so the hit-test names the handle the trader sees.
                    None => {
                        if let Some(center_y) = reference_center
                            && bracket_handle_rect(
                                tag_right,
                                center_y,
                                leg.sits_above_entry(side) != axis.is_inverted(),
                            )
                            .contains(pointer)
                        {
                            return Some(PaperControl::Handle { owner, leg });
                        }
                    }
                }
            }
        }
        let position = account.venue().position()?;
        let entry_center = visible_center(position.avg_price)?;
        if close_button_rect(tag_right, entry_center).contains(pointer) {
            return Some(PaperControl::ClosePosition);
        }
        None
    }

    /// Which resting orders state themselves in full this frame, and which
    /// of those offer their ✕. A tag opens under the pointer, while its dock row
    /// is hovered, and while dragged (a moving order offers no cancel).
    ///
    /// Computed once and read by both sides (see [`OpenTag`]); the buffer is reused.
    pub fn refresh_open_tags(
        &mut self,
        account: &PaperAccount,
        frame: &ChartFrame,
        axis: Option<&dyn PriceAxis>,
    ) {
        let mut open = std::mem::take(&mut self.open_tags);
        open.clear();
        self.fill_open_tags(&mut open, account, frame, axis);
        self.open_tags = open;
    }

    /// Whether a label writes its line's price under `pointer`, the line is in the
    /// hand, or a control stands there: an order's or a leg's open label, or the
    /// position's and a rung's, which always do. `chart` is the tag band, as in
    /// [`Self::hover_cursor`].
    #[must_use]
    pub fn label_reads_price(
        &self,
        account: &PaperAccount,
        pointer: Point,
        chart: Bounds,
        axis: &dyn PriceAxis,
    ) -> bool {
        if !self.layer_visible || self.on_chrome {
            return false;
        }
        let on_row = |price: Decimal| {
            tag_row_hit(pointer, axis.y(price.to_f64().unwrap_or_default()), chart)
        };
        let mut rungs = account
            .bracket_owners()
            .filter_map(|owner| Some(account.bracket_owner(owner)?.2))
            .filter(Bracket::is_laddered)
            .flat_map(|bracket| {
                let levels = bracket
                    .parts()
                    .map(|part| [part.stop_loss, part.take_profit]);
                levels.collect::<Vec<_>>()
            })
            .flatten()
            .flatten();
        self.active()
            || !self.open_tags.is_empty()
            || self.control_at(account, pointer, chart, axis).is_some()
            || (account.venue().position()).is_some_and(|position| on_row(position.avg_price))
            || rungs.any(on_row)
    }

    /// See [`Self::refresh_open_tags`] — split out so the order list and
    /// the buffer are never borrowed from `self` at the same time.
    fn fill_open_tags(
        &self,
        open: &mut Vec<OpenTag>,
        account: &PaperAccount,
        frame: &ChartFrame,
        axis: Option<&dyn PriceAxis>,
    ) {
        if !frame.layer_visible {
            return;
        }
        let Some(axis) = axis else {
            return;
        };
        for order in account.venue().working_orders() {
            let Some(level) = order_level(account, order) else {
                continue;
            };
            let dragged = self.drag == PaperDrag::Order(order.id);
            let price = if dragged {
                self.drag_price
                    .unwrap_or_else(|| level.to_f64().unwrap_or_default())
            } else {
                level.to_f64().unwrap_or_default()
            };
            let expanded = dragged
                || self.hovered_order == Some(order.id)
                || self.order_hover_force
                || frame
                    .pointer
                    .is_some_and(|pointer| tag_row_hit(pointer, axis.y(price), frame.tag_band()));
            if expanded {
                open.push(OpenTag {
                    key: TagKey::Order(order.id),
                    cancel: !dragged,
                });
            }
        }
        self.fill_open_legs(open, account, frame.pointer, frame.tag_band(), axis);
    }

    /// The leg tags this frame opens, appended to the order tags': a leg opens on
    /// its row (`tag_row_hit`) or under the capture hook. A leg in the hand is
    /// left out (no ✕ while moving); a ladder's rungs keep their own tags.
    fn fill_open_legs(
        &self,
        open: &mut Vec<OpenTag>,
        account: &PaperAccount,
        pointer: Option<Point>,
        chart: Bounds,
        axis: &dyn PriceAxis,
    ) {
        for owner in account.bracket_owners() {
            let Some((_, _, bracket, _)) = account.bracket_owner(owner) else {
                continue;
            };
            if bracket.is_laddered() {
                continue;
            }
            for leg in [Leg::StopLoss, Leg::TakeProfit] {
                let Some(level) = leg_level(account, owner, leg, bracket) else {
                    continue;
                };
                if self.drag == (PaperDrag::Leg { owner, leg }) {
                    continue;
                }
                let y = axis.y(level.to_f64().unwrap_or_default());
                if self.order_hover_force || pointer.is_some_and(|at| tag_row_hit(at, y, chart)) {
                    open.push(OpenTag {
                        key: TagKey::Leg(owner, leg),
                        cancel: true,
                    });
                }
            }
        }
    }

    /// Turn a pending entry-line press into the leg the pull chose, once the
    /// price in the hand stands clear of the entry.
    pub(super) fn decide_pending_leg(&mut self, account: &PaperAccount) {
        let Some(position) = account.venue().position() else {
            self.drag = PaperDrag::Blocked;
            return;
        };
        let Some(price) = self.drag_price else {
            return;
        };
        // The leg is chosen by *price*, not screen direction: on an inverted
        // chart up is the loss side for a long. The price it would say has to
        // be on that side too: a leg on the entry itself is no leg.
        let entry = position.avg_price.to_f64().unwrap_or_default();
        let above_entry = price > entry;
        let said = account.snap(price);
        if price == entry
            || said == position.avg_price
            || (said > position.avg_price) != above_entry
        {
            return;
        }
        let profit_side = match position.side {
            Side::Buy => above_entry,
            Side::Sell => !above_entry,
        };
        let leg = if profit_side {
            Leg::TakeProfit
        } else {
            Leg::StopLoss
        };
        let bracket = Bracket::whole(position.stop_loss, position.take_profit);
        // A side whose leg already exists stays blocked: that leg's own
        // line is its handle.
        self.drag = if leg.level(bracket).is_none() {
            PaperDrag::CreateLeg {
                owner: BracketTarget::Position,
                leg,
            }
        } else {
            PaperDrag::Blocked
        };
    }

    /// The cursor that announces what is under the pointer: a pointing hand
    /// over a painted control and over the position's entry line (a click flips
    /// money and points), vertical-resize over a draggable line, and `None`
    /// elsewhere so the drawings' own cursors apply.
    #[must_use]
    pub fn hover_cursor(
        &self,
        account: &PaperAccount,
        pointer: Point,
        chart: Bounds,
        axis: &dyn PriceAxis,
    ) -> Option<CursorHint> {
        if !self.layer_visible || self.on_chrome {
            return None;
        }
        if self.control_at(account, pointer, chart, axis).is_some() {
            return Some(CursorHint::PointingHand);
        }
        // While a *real* aim is painted the whole plot is the click; the aim
        // already stood down over every line and control.
        if self.real_aim() {
            return Some(CursorHint::PointingHand);
        }
        match line_at(account, pointer, axis)? {
            PaperDrag::Blocked | PaperDrag::CreatePending => Some(CursorHint::PointingHand),
            PaperDrag::Leg { .. } | PaperDrag::Rung { .. } | PaperDrag::Order(_) => {
                Some(CursorHint::ResizeVertical)
            }
            PaperDrag::None | PaperDrag::CreateLeg { .. } => None,
        }
    }
}

/// `price` after the hand moved from row `from` to row `to` of `area`: the
/// travel's worth on this frame's axis, added to the price it was at. A line
/// the axis left away from the pointer keeps its distance rather than jumping
/// to it. The move stops at the last `tick` that paints inside the area; a
/// line the axis already left outside stays there until the hand brings it back.
pub(super) fn carried(
    price: f64,
    [from, to]: [f32; 2],
    area: Bounds,
    tick: Decimal,
    axis: &dyn PriceAxis,
) -> f64 {
    // The rows go on past the edge as far as a grab may sit off its line, or
    // that line could never reach the edge.
    let slack = LINE_GRAB_RADIUS_PX + CREATE_DECIDE_THRESHOLD_PX;
    let row = |y: f32| axis.price_at(y.max(area.top() - slack).min(area.bottom() + slack));
    let travel = row(to) - row(from);
    if travel == 0.0 {
        return price;
    }
    // Half a pixel in, so the last tick's row never rounds past the edge.
    let edges = [area.top() + 0.5, area.bottom() - 0.5].map(|y| axis.price_at(y));
    let tick = tick.to_f64().filter(|tick| *tick > 0.0).unwrap_or(1.0);
    let low = (edges[0].min(edges[1]) / tick).ceil() * tick;
    let high = (edges[0].max(edges[1]) / tick).floor() * tick;
    (price + travel).clamp(low.min(price), high.max(price))
}

/// Where the line a drag names rests in the account: the price the trader
/// reads before the hand moves it. `None` for a leg being created and for a
/// line that is gone.
pub(super) fn resting_level(account: &PaperAccount, line: PaperDrag) -> Option<Decimal> {
    match line {
        PaperDrag::None | PaperDrag::CreateLeg { .. } => None,
        PaperDrag::Order(id) => {
            let orders = account.venue().working_orders();
            order_level(account, orders.iter().find(|order| order.id == id)?)
        }
        PaperDrag::Leg { owner, leg } => {
            leg_level(account, owner, leg, account.bracket_owner(owner)?.2)
        }
        PaperDrag::Rung { order, index, leg } => {
            let (.., bracket, _) = account.bracket_owner(BracketTarget::Order(order))?;
            let rung = bracket.parts().nth(index)?;
            match leg {
                Leg::StopLoss => rung.stop_loss,
                Leg::TakeProfit => rung.take_profit,
            }
        }
        PaperDrag::Blocked | PaperDrag::CreatePending => {
            Some(account.venue().position()?.avg_price)
        }
    }
}

/// The ✕ of whichever rung the pointer is over, if any, addressed by index
/// so clearing one leaves the others where they are.
fn rung_control_at(
    order: OrderId,
    bracket: Bracket,
    pointer: Point,
    tag_right: f32,
    visible_center: &impl Fn(Decimal) -> Option<f32>,
) -> Option<PaperControl> {
    for (index, part) in bracket.parts().enumerate() {
        for (level, leg) in [
            (part.stop_loss, Leg::StopLoss),
            (part.take_profit, Leg::TakeProfit),
        ] {
            if let Some(level) = level
                && let Some(center_y) = visible_center(level)
                && close_button_rect(tag_right, center_y).contains(pointer)
            {
                return Some(PaperControl::ClearRung { order, index, leg });
            }
        }
    }
    None
}

/// Which line sits under the pointer, in draw-stack priority: pending orders,
/// take profit, stop loss, then the entry line (a bracket-creating drag while
/// a leg is missing, blocked once both exist).
#[must_use]
pub fn line_at(account: &PaperAccount, pointer: Point, axis: &dyn PriceAxis) -> Option<PaperDrag> {
    let near = |price: Decimal| {
        let y = axis.y(price.to_f64().unwrap_or_default());
        (pointer.y - y).abs() <= LINE_GRAB_RADIUS_PX
    };
    for order in account.venue().working_orders().iter().rev() {
        if let Some(level) = order_level(account, order)
            && near(level)
        {
            return Some(PaperDrag::Order(order.id));
        }
    }
    // A resting entry's rungs, newest order first, matching the draw stack.
    for entry in account
        .venue()
        .working_orders()
        .iter()
        .rev()
        // Only a ladder has rungs; a whole bracket's levels stay `Leg`s.
        .filter(|order| !order.is_protective() && order.bracket.is_laddered())
    {
        for (index, part) in entry.bracket.parts().enumerate() {
            for (level, leg) in [
                (part.take_profit, Leg::TakeProfit),
                (part.stop_loss, Leg::StopLoss),
            ] {
                if level.is_some_and(near) {
                    return Some(PaperDrag::Rung {
                        order: entry.id,
                        index,
                        leg,
                    });
                }
            }
        }
    }
    for owner in account.bracket_owners() {
        let Some((.., bracket, _)) = account.bracket_owner(owner) else {
            continue;
        };
        for leg in [Leg::TakeProfit, Leg::StopLoss] {
            if let Some(level) = leg_level(account, owner, leg, bracket)
                && near(level)
            {
                return Some(PaperDrag::Leg { owner, leg });
            }
        }
    }
    let position = account.venue().position()?;
    if near(position.avg_price) {
        let creatable = position.stop_loss.is_none() || position.take_profit.is_none();
        return Some(if creatable {
            PaperDrag::CreatePending
        } else {
            PaperDrag::Blocked
        });
    }
    None
}
