//! The trading desk: the deciding half of the ticket and the chart gesture.
//!
//! Stands between a trader's hand and [`crate::PaperAccount`], the money path.
//! A functional core: the host hands over the frame as values ([`ChartFrame`]),
//! the desk updates its own state and answers with the [`ChartCommand`] a press
//! asked for, and the host carries that out. No toolkit type crosses in.

use crate::error::PaperError;
use quantick_engine::Side;
use quantick_trading::{Bracket, EntryKind, RejectReason};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;

use crate::PaperAccount;
use crate::account::{AccountEnv, ExitChoice};
use crate::risk_sizing::RiskState;
use crate::route::AccountKey;
use geometry::{CLICK_TRAVEL_PX, CREATE_DECIDE_THRESHOLD_PX};
use gesture::{AimHold, EntryPress, PressedEntry, carried, resting_level};

pub mod aim_echo;
pub mod cmd;
pub mod geometry;
pub mod gesture;
pub mod leg_tag;
pub mod mark_press;
pub mod ruler;
pub mod ticket;
mod trade_bar;

#[cfg(test)]
mod entry_click_tests;
#[cfg(test)]
mod entry_label_tests;
#[cfg(test)]
mod entry_press_tests;
#[cfg(test)]
mod flow_tests;
#[cfg(test)]
mod side_axis_tests;
#[cfg(test)]
mod still_hand_tests;
#[cfg(test)]
mod strayed_press_tests;
#[cfg(test)]
mod tests;

pub use aim_echo::AimPaint;
pub use cmd::{
    CmdEntryKind, CmdGuidance, CmdModifier, CmdPreview, CmdPreviewForce, CmdTradingSettings,
    HeldKeys, resolve_cmd_kind,
};
pub use geometry::{Bounds, Point, PriceAxis};
pub use gesture::{
    ArmedPlacement, ChartCommand, ChartFrame, ClickPass, ClickRefusal, CursorHint, Gesture,
    InputOutcome, OpenTag, PaperControl, PaperDrag, ShownLevel, TagKey, line_at,
};
pub use mark_press::{MarkTarget, Marks};
pub use ruler::Ruler;
pub use ticket::Ticket;
pub use trade_bar::{
    BREAKEVEN_NOT_IN_PROFIT, EntryTexts, NO_MARKET_YET, PositionActions, TRADE_CLOSE_WIDTH_PX,
    TRADE_ENTRY_WIDTH_PX, TRADE_GAP_PX, TRADE_REVERSE_LABEL, TRADE_REVERSE_WIDTH_PX, TradeBar,
    W_TRADE,
};

/// Whether the strategy editor is up, what it has open and whether it holds
/// an edit not yet saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StrategyEditor {
    pub open: bool,
    /// An edit inside the editor that has not been saved yet.
    pub dirty: bool,
    /// Which strategy the editor has open; `None` while the list is empty.
    pub editing: Option<usize>,
}

impl StrategyEditor {
    /// Open the editor on the strategy the ticket is armed with, else the
    /// first of `count`.
    pub fn open_on(&mut self, selected: Option<usize>, count: usize) {
        self.open = true;
        self.editing = selected.or(if count == 0 { None } else { Some(0) });
    }

    /// Never leave a blank right pane while the list holds strategies: open on the
    /// one the ticket is armed with, else the first. The list can shrink under
    /// an open editor, so a place past its end is settled the same way.
    pub fn settle_editing(&mut self, selected: Option<usize>, count: usize) {
        if self.editing.is_none_or(|index| index >= count) {
            self.editing = (count != 0).then(|| selected.unwrap_or(0));
        }
    }

    /// A strategy was appended; the list now holds `count`.
    pub fn added(&mut self, count: usize) {
        self.editing = count.checked_sub(1);
        self.dirty = true;
    }

    /// The strategy at `index` was removed; the list now holds `count`.
    pub fn removed(&mut self, index: usize, count: usize) {
        self.editing = if count == 0 {
            None
        } else {
            Some(index.min(count - 1))
        };
        self.dirty = true;
    }

    /// Close the editor. Closing is the save point: answers whether there
    /// is an edit to persist, once.
    pub fn close(&mut self) -> bool {
        self.open = false;
        std::mem::take(&mut self.dirty)
    }
}

/// Where a held key aims: what the label's price and row are read from.
struct AimAt {
    side: Side,
    /// The capture hook's, not a hand's ([`CmdPreview::forced`]).
    forced: bool,
    price: Decimal,
    raw_price: f64,
    mark: Decimal,
    pointer: Point,
}

/// The desk's whole state: the typed ticket, the ruler, the cmd gesture's
/// settings and the armed click, the chart gesture and the strategy editor.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Desk {
    pub ticket: Ticket,
    /// How far the wheel has wound the projected bracket, and each
    /// instrument's step.
    pub ruler: Ruler,
    /// Cmd trading: the toggle and its two key bindings (app-wide; the
    /// host persists and fans out changes).
    pub cmd_trading: CmdTradingSettings,
    /// The entry the next chart click places, if one is armed.
    pub armed: Option<ArmedPlacement>,
    /// The chart gesture's per-frame state.
    pub gesture: Gesture,
    pub strategy_editor: StrategyEditor,
    /// A chart click flipped the P&L switch and the host has not saved it
    /// yet; see [`Self::take_pnl_flip`].
    pnl_flipped: bool,
    /// Whose book the last pass read ([`PaperAccount::shown_account`]).
    shown: Option<Option<AccountKey>>,
    /// Whose book the line in the hand was taken from.
    taken_on: Option<Option<AccountKey>>,
}

impl Desk {
    /// Install cmd-trading settings: the host's fan-out on boot and on any tab's change.
    pub fn set_cmd_trading(&mut self, settings: CmdTradingSettings) {
        self.cmd_trading = settings;
        if !settings.enabled {
            self.gesture.cmd_preview = None;
        }
    }

    /// The support line under the entry buttons: what the next press does.
    #[must_use]
    pub fn entry_hint(&self) -> &'static str {
        if self.armed.is_some() {
            "Click the chart at your price. Esc cancels."
        } else if self.ticket.order_type == EntryKind::Market {
            "Market orders fill at the next print."
        } else {
            "The button arms a click; the next chart click rests the order there."
        }
    }

    /// How far one notch walks this instrument's ruler, in points: what the
    /// trader typed for the account's symbol, else the derived default.
    #[must_use]
    pub fn ruler_step(&self, account: &PaperAccount) -> Decimal {
        self.ruler
            .step_for(account.symbol(), account.derived_ruler_step())
    }

    /// The ruler's projected stop and target around an aimed entry; see
    /// [`Ruler::levels`].
    #[must_use]
    pub fn ruler_levels(
        &self,
        account: &PaperAccount,
        side: Side,
        price: Decimal,
    ) -> (Option<Decimal>, Option<Decimal>) {
        self.ruler.levels(side, price, self.ruler_step(account))
    }

    /// Everything the account needs from the ticket for one call.
    ///
    /// Built per call and never kept: a stored copy would go stale.
    #[must_use]
    pub fn account_env(&self, account: &PaperAccount, side: Side, price: Decimal) -> AccountEnv {
        AccountEnv {
            ruler_levels: match self.ruler_levels(account, side, price) {
                (Some(stop), Some(target)) => Some((stop, target)),
                _ => None,
            },
            form: self.ticket.form(),
        }
    }

    /// The reading half of [`Ticket::parse_bracket`]: the same arithmetic
    /// with no complaint, so the projection can ask what the ticket says
    /// without putting a message on screen every frame.
    #[must_use]
    pub fn ticket_bracket(&self, side: Side, reference: Decimal) -> Bracket {
        self.ticket.form().bracket(side, reference)
    }

    /// The typed offsets around `price` while the exit selector says Manual;
    /// hidden boxes say nothing, so they cannot refuse an order either.
    ///
    /// # Errors
    ///
    /// The ticket's complaint about an offset that does not parse.
    pub fn typed_bracket(
        &self,
        account: &PaperAccount,
        side: Side,
        price: Decimal,
    ) -> Result<Bracket, PaperError> {
        if account.exit_choice() == ExitChoice::Manual {
            self.ticket.parse_bracket(side, price)
        } else {
            Ok(Bracket::none())
        }
    }

    /// The entry buttons' hover: the size and the exits a press will use.
    #[must_use]
    pub fn entry_hover(&self, account: &PaperAccount, side: Side) -> String {
        let exits = match account.exit_choice() {
            ExitChoice::Manual => None,
            ExitChoice::None => Some("no protective bracket set".to_owned()),
            ExitChoice::Plan(_) => {
                (account.selected_order_strategy()).map(|plan| format!("exit plan {}", plan.name))
            }
        };
        self.ticket.entry_hover(side, exits.as_deref())
    }

    /// The risk read, and whether it blocks an entry: the one read the
    /// entry button, the ticket's own line and the control plane share,
    /// taken at the mark (zero while there is none) as a buy.
    #[must_use]
    pub fn risk_report(&self, account: &PaperAccount) -> (RiskState, bool) {
        let reference = account.mark_price().unwrap_or_default();
        account.risk_report(&self.account_env(account, Side::Buy, reference))
    }

    /// The entry button's label for `side`; see [`ticket::entry_label`].
    ///
    /// Names the size the press would actually send, not what the field reads.
    #[must_use]
    pub fn entry_label(&self, account: &PaperAccount, side: Side) -> String {
        ticket::entry_label(
            side,
            self.entry_quantity(account),
            account.venue().position(),
        )
    }

    /// The size an entry press would send: the risk-derived one, else the
    /// typed field.
    pub fn entry_quantity(&self, account: &PaperAccount) -> Option<Decimal> {
        let derived = self.risk_report(account).0.derived_quantity();
        derived.or_else(|| self.ticket.quantity_preview())
    }

    /// Cancel the transient chart interaction — an armed placement, else a
    /// grabbed line or a press on the aim (dropped without submitting). Answers whether there was
    /// something to cancel, so an escape stack spends exactly one layer.
    pub fn cancel_gesture(&mut self) -> bool {
        self.armed.take().is_some()
            || self.gesture.drop_drag()
            || self.gesture.entry_press.take().is_some()
    }

    /// Whether a chart click or the report's switch moved the P&L figure
    /// since the last ask: the tab's shared-settings outbox takes it as a
    /// risk-settings change, which its host persists and fans out.
    pub fn take_pnl_flip(&mut self) -> bool {
        std::mem::take(&mut self.pnl_flipped)
    }

    /// The report's switch picked a figure; see [`Self::take_pnl_flip`].
    pub fn note_pnl_pick(&mut self) {
        self.pnl_flipped = true;
    }

    /// The source rebuilt its timeline: nothing armed, nothing in the hand.
    pub fn reset_timeline(&mut self) {
        self.armed = None;
        self.gesture.aim_hold = None;
        self.gesture.entry_press = None;
        self.gesture.drop_drag();
    }

    /// Rest a limit/stop entry at `raw_price` with the ticket's quantity
    /// and offsets; answers whether the simulator accepted it.
    ///
    /// # Errors
    ///
    /// The ticket's complaint about an offset that does not parse, for the
    /// host to show beside the box; nothing reaches the venue then.
    pub fn place_resting(
        &self,
        account: &mut PaperAccount,
        side: Side,
        kind: EntryKind,
        raw_price: f64,
    ) -> Result<bool, PaperError> {
        let price = account.snap(raw_price);
        let ticket = self
            .typed_bracket(account, side, price)
            .map_err(|complaint| {
                PaperError::invalid(format!("{}: {complaint}", account.route_kind().word()))
            })?;
        let env = self.account_env(account, side, price);
        Ok(account.place_resting(side, kind, price, ticket, &env))
    }

    /// Carry out what a press asked for, through the account's own funnel.
    ///
    /// # Errors
    ///
    /// The ticket's complaint when a placement's offsets do not parse (see
    /// [`Self::place_resting`]), or why a click sends nothing.
    pub fn carry_out(
        &mut self,
        account: &mut PaperAccount,
        command: ChartCommand,
    ) -> Result<(), PaperError> {
        // Whatever is not named here waits for the broker venue.
        let waits = !matches!(
            command,
            ChartCommand::PlaceResting { .. }
                | ChartCommand::PlaceArmed { .. }
                | ChartCommand::Refuse(_)
                | ChartCommand::FlipPnl
        );
        if waits && account.nothing_goes_out().is_some() {
            return Ok(());
        }
        match command {
            ChartCommand::ClosePosition => {
                account.close_position();
            }
            ChartCommand::AmendLeg { owner, leg, price } => account.amend_leg(owner, leg, price),
            ChartCommand::AmendRung {
                order,
                index,
                leg,
                price,
            } => account.amend_rung(order, index, leg, price),
            ChartCommand::CancelOrder(id) => {
                account.cancel_order(id);
            }
            ChartCommand::AmendOrder { id, price } => {
                account.amend_order_price(id, price);
            }
            ChartCommand::PlaceResting {
                side,
                kind,
                raw_price,
            } => {
                if self.place_resting(account, side, kind, raw_price)? {
                    self.ruler.clear();
                }
            }
            // The armed click: place at the clicked price and disarm on
            // success; stays armed on a rejection, which the toast explains.
            ChartCommand::PlaceArmed { armed, raw_price } => {
                if self.place_resting(account, armed.side, armed.kind, raw_price)? {
                    self.armed = None;
                    self.ruler.clear();
                }
            }
            ChartCommand::Refuse(refusal) => {
                let word = account.route_kind().word();
                return Err(PaperError::Refused(format!("{word}: {refusal}")));
            }
            ChartCommand::FlipPnl => {
                account.flip_pnl_primary();
                self.pnl_flipped = true;
            }
        }
        Ok(())
    }

    /// The hand `panned` `pane`, taking its axis along: the aim over it starts
    /// again under the pointer, or the pan's travel would count twice.
    pub fn follow_pan(&mut self, pane: usize, panned: bool) {
        (self.gesture.aim_hold).take_if(|held| panned && held.pane == pane);
    }

    /// Carry the held key's aim to this frame's pointer. The axis is read
    /// afresh only when the aim starts: a key newly held, a pointer newly over
    /// this side of this pane, whose price axis is its own, or
    /// [`Self::follow_pan`].
    ///
    /// A docked pane and a floating chart each run a pass in one frame, so a
    /// pass starts an aim only where one may show, and a pane that does not
    /// hold it never touches it.
    fn hold_aim(
        &mut self,
        account: &PaperAccount,
        frame: &ChartFrame,
        axis: Option<&dyn PriceAxis>,
    ) {
        let own = self.gesture.aim_hold.filter(|held| held.pane == frame.pane);
        let held = own.filter(|held| held.tape == frame.tape);
        let aiming = self.cmd_trading.enabled
            && self.cmd_trading.aimed_side(frame.keys).is_some()
            && !frame.on_chrome
            && (held.is_some()
                || frame.layer_visible && !frame.canvas_claimed && self.armed.is_none());
        let hand = frame
            .pointer
            .filter(|pointer| aiming && frame.aim_area.contains(*pointer));
        if let (Some(hand), Some(axis)) = (hand, axis) {
            let price = held.map_or_else(
                || axis.price_at(hand.y),
                |held| {
                    let rows = [held.hand.y, hand.y];
                    carried(held.price, rows, frame.aim_area, account.tick(), axis)
                },
            );
            let mark = account.mark_price();
            self.gesture.aim_hold = Some(AimHold {
                marks: [held.map_or(mark, |held| held.marks[1]), mark],
                label: held.and_then(|held| held.label),
                pane: frame.pane,
                tape: frame.tape,
                hand,
                price,
            });
        } else if own.is_some() {
            self.gesture.aim_hold = None;
        }
    }

    /// Where the frame's pointer and held keys aim, whatever may rest there, or
    /// `None` where they aim nowhere.
    fn aim_at(
        &self,
        account: &PaperAccount,
        frame: &ChartFrame,
        axis: Option<&dyn PriceAxis>,
    ) -> Option<AimAt> {
        if !self.cmd_trading.enabled || !frame.layer_visible {
            return None;
        }
        // A drawing handle, a live quick range or the pane's chrome (`on_chrome`) owns
        // the press, so no label paints over it.
        if frame.canvas_claimed || frame.on_chrome {
            return None;
        }
        // An armed limit/stop is an intent already stated: a held modifier must not
        // turn that click into a different order.
        if self.armed.is_some() {
            return None;
        }
        let axis = axis?;
        let (pointer, side, forced) = match self.gesture.cmd_preview_force {
            // The harness has no hand: park the pointer mid-chart, or at the hook's x,
            // which wins over a stray real pointer. Measured across the candles' band.
            Some(force) => {
                let band = frame.tag_band();
                let pointer = match force.x_fraction {
                    Some(fraction) => Point::new(
                        band.left() + band.width() * fraction,
                        frame
                            .pointer
                            .map_or_else(|| band.center().y, |pointer| pointer.y),
                    ),
                    None => frame.pointer.unwrap_or(band.center()),
                };
                (pointer, force.side, true)
            }
            None => {
                let pointer = frame.pointer?;
                let side = self.cmd_trading.aimed_side(frame.keys)?;
                (pointer, side, false)
            }
        };
        if !frame.aim_area.contains(pointer) {
            return None;
        }
        // The desk's own furniture outranks the aim: an ✕, a bracket handle or any
        // line a press would grab, or the modifier would rest an order on top of it.
        if self
            .gesture
            .control_at(account, pointer, frame.tag_band(), axis)
            .is_some()
            || line_at(account, pointer, axis).is_some()
        {
            return None;
        }
        let mark = account.mark_price()?;
        // A press keeps the price it went down on until the button is up.
        let pressed = (self.gesture.entry_press).filter(|press| {
            press.pane == frame.pane && press.entry.side == side && !frame.primary_pressed
        });
        let raw_price = match (pressed, self.gesture.aim_hold) {
            (Some(press), _) if !forced => press.entry.raw_price,
            (_, Some(held)) if !forced && (held.pane, held.tape) == (frame.pane, frame.tape) => {
                held.price
            }
            _ => axis.price_at(pointer.y),
        };
        let price = match pressed {
            Some(press) if !forced => press.entry.price,
            _ => account.snap(raw_price),
        };
        // The aim rides its price's own row, which leaves the pointer's when the
        // axis moves. Off the pane it would place a price nobody sees, and on a
        // paper line it would rest on top of it.
        let pointer = Point::new(pointer.x, axis.y(raw_price));
        if !frame.aim_area.contains(pointer) || line_at(account, pointer, axis).is_some() {
            return None;
        }
        Some(AimAt {
            side,
            forced,
            price,
            raw_price,
            mark,
            pointer,
        })
    }

    /// The aim the frame's pointer and held keys describe, or `None` where
    /// there is none to show.
    #[must_use]
    pub fn compute_cmd_preview(
        &self,
        account: &PaperAccount,
        frame: &ChartFrame,
        axis: Option<&dyn PriceAxis>,
    ) -> Option<CmdPreview> {
        let AimAt {
            side,
            forced,
            price,
            raw_price,
            mark,
            pointer,
        } = self.aim_at(account, frame, axis)?;
        // The context menu's own validity table, plus the trader's stated
        // kind. `None` stands the aim down rather than substituting the
        // other kind — see `resolve_cmd_kind`.
        let kind = resolve_cmd_kind(self.cmd_trading.kind, side, price, mark)?;
        let ticket = self.ticket_bracket(side, price);
        let env = self.account_env(account, side, price);
        let sent = account.entry_as_sent(side, price, ticket, &env);
        let (quantity, bracket) = match sent {
            Some((quantity, bracket)) => (Some(quantity), bracket),
            None => {
                let bracket = account.aim_bracket(side, price, Decimal::ONE, ticket, &env);
                (None, bracket)
            }
        };
        Some(CmdPreview {
            side,
            kind,
            price,
            raw_price,
            pointer,
            tape: frame.tape,
            forced,
            bracket,
            quantity,
            ruler_ticks: self.ruler.notches,
        })
    }

    /// The size and the bracket a click at `price` sends; `None` where it would
    /// send nothing.
    fn shown_order(
        &self,
        account: &PaperAccount,
        side: Side,
        price: Decimal,
    ) -> (Option<Decimal>, Option<Bracket>) {
        let ticket = self.ticket_bracket(side, price);
        let env = self.account_env(account, side, price);
        (account.entry_as_sent(side, price, ticket, &env)).unzip()
    }

    /// Route one frame's pointer to the simulated lines.
    ///
    /// The answer says whether paper trading owns the gesture this frame (no pan,
    /// no drawing selection under it) and carries the command a press asked for.
    pub fn handle_input(
        &mut self,
        account: &PaperAccount,
        frame: &ChartFrame,
        axis: Option<&dyn PriceAxis>,
    ) -> InputOutcome {
        // An entry pressed on one account is never let go on another.
        let shown = account.shown_account();
        if std::mem::replace(&mut self.shown, shown) != shown {
            self.gesture.entry_press = None;
        }
        // A press is read where the button went down, never where its frame left
        // the hand. One that strayed past a click by then pressed nothing here.
        let pressed_at = (frame.click.pressed_at).filter(|_| frame.primary_pressed);
        let near =
            |at: Point| (frame.pointer).is_some_and(|now| at.distance(now) <= CLICK_TRAVEL_PX);
        let strayed = pressed_at.is_some_and(|at| !near(at));
        let frame = &ChartFrame {
            pointer: pressed_at.or(frame.pointer),
            click: ClickPass {
                lost: frame.click.lost || strayed,
                ..frame.click
            },
            ..*frame
        };
        // Three per-frame facts, in dependency order (the aim yields to an open ✕):
        // written once here and read by the paint, the press and `hover_cursor`.
        self.gesture.layer_visible = frame.layer_visible;
        self.gesture.on_chrome = frame.on_chrome;
        self.gesture.refresh_open_tags(account, frame, axis);
        self.hold_aim(account, frame, axis);
        self.gesture.cmd_preview = self.compute_cmd_preview(account, frame, axis);

        // The ruler: with the aim up, the wheel walks stop and target out from the
        // pointer one step per notch, the same on both sides (1:1). A forced aim never
        // spends the wheel. Pressing the wheel, or letting go of the aim, clears it:
        // a distance rolled for one trade must not ride along on the next.
        let held = self.cmd_trading.enabled && self.cmd_trading.aimed_side(frame.keys).is_some();
        if std::mem::replace(&mut self.gesture.aim_held, held) && !held {
            self.ruler.clear();
        }
        if frame.middle_pressed && self.gesture.real_aim() && self.ruler.clear() {
            self.gesture.cmd_preview = self.compute_cmd_preview(account, frame, axis);
        }
        self.gesture.scroll_consumed = false;
        if frame.scroll_y.abs() > f32::EPSILON && self.gesture.real_aim() {
            self.ruler.step(frame.scroll_y);
            self.ruler.rolled = true;
            self.gesture.scroll_consumed = true;
            self.gesture.cmd_preview = self.compute_cmd_preview(account, frame, axis);
        }

        // A new press, a hidden layer or the hand over another pane ends the
        // press on an entry; a pass the hand is not over leaves it alone.
        self.gesture.entry_press.take_if(|press| {
            if press.pane == frame.pane {
                frame.primary_pressed || !frame.layer_visible
            } else {
                !frame.on_chrome && (frame.pointer).is_some_and(|at| frame.aim_area.contains(at))
            }
        });

        // Nothing paper is painted while its layer is off, so nothing
        // paper takes the press: an invisible line is not a control.
        if !frame.layer_visible {
            self.gesture.drop_drag();
            self.gesture.marks.drop_hand();
            return InputOutcome {
                owned: false,
                command: None,
            };
        }
        let mut outcome = self.press(account, frame, axis, strayed);
        let free = !outcome.owned && outcome.command.is_none();
        let free = free && !self.holds_press(account, frame, axis);
        outcome.owned |= self.gesture.marks.hear(frame, free);
        // Only now: the press reads the label of the pass before, a refused click
        // shows none, and another pane's pass says nothing about this aim.
        if let Some(held) = &mut self.gesture.aim_hold
            && held.pane == frame.pane
        {
            held.label = self.gesture.cmd_preview.or(held.label);
        }
        outcome
    }

    /// Whether this pointer is the orders': an entry armed or aimed, or a line
    /// (its whole row, the axis too), label or control of theirs under it.
    fn holds_press(
        &self,
        account: &PaperAccount,
        frame: &ChartFrame,
        axis: Option<&dyn PriceAxis>,
    ) -> bool {
        let (Some(at), Some(axis)) = (frame.pointer, axis) else {
            return true;
        };
        let chart = frame.tag_band();
        self.armed.is_some()
            || frame.keys != HeldKeys::default()
            || self.gesture.control_at(account, at, chart, axis).is_some()
            || line_at(account, at, axis).is_some()
            || self.gesture.label_reads_price(account, at, chart, axis)
    }

    /// The press half of [`Self::handle_input`], once the frame's facts are
    /// written. A press that `strayed` takes no control and no line, and
    /// [`ClickPass::lost`] keeps it from being an entry's click.
    fn press(
        &mut self,
        account: &PaperAccount,
        frame: &ChartFrame,
        axis: Option<&dyn PriceAxis>,
        strayed: bool,
    ) -> InputOutcome {
        // A new press with a line still in the hand means that line's
        // release never reached the desk: it is let go unsubmitted, so this
        // press, on the chart or its chrome, never carries the old line.
        if frame.primary_pressed {
            self.gesture.drop_drag();
        }
        // A press on the pane's chrome (the tape chip, the lane divider, a
        // floating control) is the chrome's: no ✕, aim, armed click or line
        // grab below starts there. A drag already in the hand keeps going.
        let frame = &ChartFrame {
            primary_pressed: frame.primary_pressed && !frame.on_chrome,
            ..*frame
        };
        let idle = self.gesture.drag == PaperDrag::None;
        if idle {
            self.taken_on = self.shown;
        }
        let takes = frame.primary_pressed && idle && !strayed;
        // An overlay control (a tag's ✕, a bracket handle) takes the press before
        // everything: the armed click must never eat the ✕, nor the line grab steal it.
        // The hit is geometric from this frame's axis; a rect cached from the last
        // paint goes stale the moment a live chart autoscales.
        if takes
            && let Some(pointer) = frame.pointer
            && let Some(axis) = axis
            && let Some(control) = self
                .gesture
                .control_at(account, pointer, frame.tag_band(), axis)
        {
            let command = self.press_control(control, pointer, axis);
            // A handle puts its leg in the hand; a click on it whose release
            // came in this same frame lets go here, setting the leg where a
            // two-frame click on the handle would.
            let command = match command {
                None if frame.primary_released && self.gesture.active() => self.release(account),
                command => command,
            };
            return InputOutcome::claimed(command);
        }

        // An entry, aimed or armed, before any line grab: the aim already stood
        // down wherever anything else holds the pixel, and an armed click takes
        // the chart anywhere the aim could live.
        if let Some(outcome) = self.entry_click(account, frame, axis) {
            return outcome;
        }

        // Grab a line, across the whole plot: the aim stands down near a
        // line over the tape lane too (`line_at`), so the grab must answer
        // there or that band would be dead to both.
        if takes
            && let Some(pointer) = frame.pointer
            && frame.aim_area.contains(pointer)
            && let Some(axis) = axis
            && let Some(target) = line_at(account, pointer, axis)
        {
            self.gesture.drag = target;
            // The line is taken where it rests, not where in its grab band the
            // pointer landed.
            self.gesture.drag_price = resting_level(account, target)
                .and_then(|level| level.to_f64())
                .or_else(|| Some(axis.price_at(pointer.y)));
            self.gesture.press_y = Some(pointer.y);
            self.gesture.hand_y = Some(pointer.y);
            // A quick click brings its release in the press's own frame: it
            // lets go here, or the line would stay in the hand with the
            // button up and the next drag would carry it instead of grabbing.
            let command = frame.primary_released.then(|| self.release(account));
            return InputOutcome::claimed(command.flatten());
        }
        if idle {
            return InputOutcome {
                owned: false,
                command: None,
            };
        }

        // Follow the pointer while dragging, and on the release frame too:
        // egui reports the movement since the last frame only with the
        // release, so a quick flick's whole pull arrives there. A press that
        // started on the entry line commits to one bracket leg on its first
        // real pull: towards the profit side it creates the take profit,
        // towards the losing side the stop — and a side whose leg already
        // exists stays blocked (that leg's own line is its handle).
        if (frame.primary_down || frame.primary_released)
            && let (Some(pointer), Some(axis)) = (frame.pointer, axis)
        {
            self.follow(account, pointer, frame.aim_area, axis);
        }
        if frame.primary_down {
            return InputOutcome::claimed(None);
        }

        // Drop: submit the new price; the simulator answers (a rejection
        // snaps the line back and the toast explains why). Creating a leg
        // and repricing it are the same command — the bracket is replaced
        // wholesale either way.
        if frame.primary_released {
            return InputOutcome::claimed(self.release(account));
        }
        // A line is never held with the button up. Its release never reached
        // the desk (the pane skipped those frames, the window lost the
        // pointer), so nothing confirmed a price: it is let go unsubmitted
        // rather than sent later at a price the market may have left.
        self.gesture.drop_drag();
        InputOutcome {
            owned: false,
            command: None,
        }
    }

    /// Which entry a press here goes down on, and its raw price: the held key's
    /// aim, else the armed ticket at the pointer. A forced aim never places.
    fn entry_here(
        &self,
        account: &PaperAccount,
        frame: &ChartFrame,
        axis: Option<&dyn PriceAxis>,
    ) -> Option<(Option<ArmedPlacement>, Side, f64)> {
        let Some(armed) = self.armed else {
            let aim = (self.aim_at(account, frame, axis)).filter(|aim| !aim.forced)?;
            return Some((None, aim.side, aim.raw_price));
        };
        let pointer =
            (frame.pointer).filter(|at| !frame.on_chrome && frame.aim_area.contains(*at))?;
        Some((Some(armed), armed.side, axis?.price_at(pointer.y)))
    }

    /// The entry this frame's press goes down on, and why its click would send
    /// nothing. `None` leaves the press to the lines and the pan, as where a
    /// stated kind never could rest and no label showed.
    fn pressed_entry(
        &self,
        account: &PaperAccount,
        frame: &ChartFrame,
        axis: Option<&dyn PriceAxis>,
    ) -> Option<(PressedEntry, Option<ClickRefusal>)> {
        let (armed, side, raw_price) = self.entry_here(account, frame, axis)?;
        let (price, mark) = (account.snap(raw_price), account.mark_price());
        let (kind, refusal) = if let Some(armed) = armed {
            let reason = RejectReason::of_resting(side, armed.kind, price, mark);
            (Some(armed.kind), reason.map(ClickRefusal::CannotRest))
        } else {
            let kind_at = |mark| resolve_cmd_kind(self.cmd_trading.kind, side, price, mark);
            // The hand answers the label on screen, drawn a pass ago.
            let before = self.gesture.aim_hold.map_or(mark, |held| held.marks[0]);
            let (kind, shown) = (mark.and_then(kind_at), before.and_then(kind_at));
            let refusal = if mark == Some(price) {
                Some(ClickRefusal::AtMarket(price))
            } else {
                (kind != shown).then_some(ClickRefusal::Reached(price))
            };
            if kind.is_none() && refusal.is_none() {
                return None;
            }
            (kind, refusal)
        };
        let (quantity, bracket) = self.shown_order(account, side, price);
        let entry = PressedEntry {
            armed,
            side,
            kind,
            raw_price,
            price,
            quantity,
            bracket,
        };
        Some((entry, refusal))
    }

    /// Whether an earlier pass's label already said this very order. An armed
    /// ticket has no label to ask.
    fn was_shown(&self, entry: &PressedEntry) -> bool {
        let label = self.gesture.aim_hold.and_then(|held| held.label);
        entry.armed.is_some()
            || label.is_some_and(|label| {
                (label.side, Some(label.kind), label.price)
                    == (entry.side, entry.kind, entry.price)
                    && label.quantity == entry.quantity
                    // A refused entry has no bracket, and the account says why.
                    && entry.bracket.is_none_or(|bracket| bracket == label.bracket)
            })
    }

    /// What this frame holds against the entry pressed earlier.
    fn against(
        &self,
        account: &PaperAccount,
        entry: &PressedEntry,
        released: bool,
    ) -> Option<ClickRefusal> {
        let (side, kind, price) = (entry.side, entry.kind?, entry.price);
        let mark = account.mark_price();
        if let Some(reason) = RejectReason::of_resting(side, kind, price, mark) {
            return Some(match mark {
                Some(_) => ClickRefusal::Reached(price),
                None => ClickRefusal::CannotRest(reason),
            });
        }
        let may_rest = resolve_cmd_kind(self.cmd_trading.kind, side, price, mark?);
        if entry.armed.is_none() && may_rest != Some(kind) {
            return Some(ClickRefusal::KindChanged);
        }
        let (size, bracket) = self.shown_order(account, side, price);
        if size != entry.quantity {
            return Some(ClickRefusal::SizeChanged);
        }
        // Held, the label shows the new distances before the release can send them.
        let unseen = released || entry.armed.is_some();
        (unseen && bracket != entry.bracket).then_some(ClickRefusal::ProtectionChanged)
    }

    /// The click that sends an entry. The press fixes its side, kind, price and
    /// size; the release sends exactly those, with the stop and target the label
    /// last showed, if the entry stood there all along and the hand stayed within
    /// a click. Otherwise the press ends for good, so a pan leaves no order
    /// behind. What stands against it ([`ClickRefusal`]) takes the label away and
    /// sends nothing at the release but the reason. `None` leaves the frame to the
    /// lines and the pan; until the hand travels, the press holds the chart still.
    fn entry_click(
        &mut self,
        account: &PaperAccount,
        frame: &ChartFrame,
        axis: Option<&dyn PriceAxis>,
    ) -> Option<InputOutcome> {
        let click = frame.click;
        let still = |at: Point| {
            !click.lost && (frame.pointer).is_some_and(|now| at.distance(now) <= CLICK_TRAVEL_PX)
        };
        if frame.primary_pressed {
            let (entry, refusal) = self.pressed_entry(account, frame, axis)?;
            // Button up again: the whole click fitted in this one frame.
            let let_go = frame.primary_released && !frame.primary_down;
            let unseen = let_go && !self.was_shown(&entry);
            let refusal = refusal.or(unseen.then_some(ClickRefusal::NotShown));
            let press = EntryPress {
                pane: frame.pane,
                pass: click.pass,
                at: click.pressed_at.or(frame.pointer)?,
                entry,
                refusal,
            };
            if refusal.is_some() {
                self.gesture.cmd_preview = None;
            }
            let still = still(press.at);
            self.gesture.entry_press = (!let_go && still).then_some(press);
            let command = press.command().filter(|_| let_go && still);
            return Some(InputOutcome::claimed(command));
        }
        let here = self.entry_here(account, frame, axis);
        let mut press = (self.gesture.entry_press).take_if(|press| press.pane == frame.pane)?;
        let entry = press.entry;
        let (armed, side, _) = here?;
        let unbroken = (click.pass.checked_sub(press.pass)).is_some_and(|gap| gap <= 1);
        // Off the plot it would rest where nobody sees it.
        let row = Point::new(press.at.x, axis?.y(entry.raw_price));
        let held = unbroken && still(press.at) && frame.aim_area.contains(row);
        if !held || (armed, side) != (entry.armed, entry.side) {
            return None;
        }
        press.pass = click.pass;
        let against = || self.against(account, &entry, frame.primary_released);
        press.refusal = press.refusal.or_else(against);
        if entry.armed.is_none() {
            (_, press.entry.bracket) = self.shown_order(account, side, entry.price);
        }
        if press.refusal.is_some() {
            self.gesture.cmd_preview = None;
        }
        if frame.primary_released {
            // The release stays the canvas's too, as any click's does.
            return Some(InputOutcome {
                owned: false,
                command: press.command(),
            });
        }
        if !frame.primary_down {
            return None;
        }
        self.gesture.entry_press = Some(press);
        Some(InputOutcome::claimed(None))
    }

    /// Carry the line in the hand by the pointer's own travel, held inside the
    /// chart, and let a pending entry-line press decide its leg.
    ///
    /// Only the travel is read through the axis: a chart that rescales or
    /// slides under a still pointer never changes the price. The travel that
    /// tells a pull from a click moves nothing, so a click leaves the line
    /// where it was painted.
    fn follow(
        &mut self,
        account: &PaperAccount,
        pointer: Point,
        chart: Bounds,
        axis: &dyn PriceAxis,
    ) {
        // Another book for a moment: the hand's travel counts once its own is back.
        if self.shown != self.taken_on && self.shown != Some(None) {
            return;
        }
        let mut from = self.gesture.hand_y.replace(pointer.y).unwrap_or(pointer.y);
        if let Some(pressed) = self.gesture.press_y {
            let travel = pointer.y - pressed;
            if travel.abs() < CREATE_DECIDE_THRESHOLD_PX {
                return;
            }
            self.gesture.press_y = None;
            from = pressed + CREATE_DECIDE_THRESHOLD_PX.copysign(travel);
            // The level it showed until now, if the venue moved it since the press.
            if let Some(level) = resting_level(account, self.gesture.drag) {
                self.gesture.drag_price = level.to_f64();
            }
        }
        let Some(price) = self.gesture.drag_price else {
            return;
        };
        self.gesture.drag_price = Some(carried(
            price,
            [from, pointer.y],
            chart,
            account.tick(),
            axis,
        ));
        if self.gesture.drag == PaperDrag::CreatePending {
            self.gesture.decide_pending_leg(account);
        }
    }

    /// What a press on an overlay control asks for. A handle asks for
    /// nothing yet: it puts its leg in the hand at the pointer's price, and
    /// the release asks.
    fn press_control(
        &mut self,
        control: PaperControl,
        pointer: Point,
        axis: &dyn PriceAxis,
    ) -> Option<ChartCommand> {
        match control {
            PaperControl::ClosePosition => Some(ChartCommand::ClosePosition),
            PaperControl::ClearLeg { owner, leg } => Some(ChartCommand::AmendLeg {
                owner,
                leg,
                price: None,
            }),
            PaperControl::ClearRung { order, index, leg } => Some(ChartCommand::AmendRung {
                order,
                index,
                leg,
                price: None,
            }),
            PaperControl::CancelOrder(id) => Some(ChartCommand::CancelOrder(id)),
            PaperControl::Handle { owner, leg } => {
                self.gesture.drag = PaperDrag::CreateLeg { owner, leg };
                self.gesture.drag_price = Some(axis.price_at(pointer.y));
                self.gesture.hand_y = Some(pointer.y);
                None
            }
        }
    }

    /// Let go of the line in the hand: what it asks for at the snapped
    /// price it was dropped on, if anything.
    ///
    /// A press on a line that never travelled is a click and moves nothing:
    /// on a working order it asks for nothing, on the position's line or a
    /// leg it flips money and points. A line set back on its own level asks
    /// for nothing either.
    fn release(&mut self, account: &PaperAccount) -> Option<ChartCommand> {
        let drag = std::mem::take(&mut self.gesture.drag);
        let clicked = self.gesture.press_y.take().is_some();
        self.gesture.hand_y = None;
        let price = account.snap(self.gesture.drag_price.take()?);
        let other = self.shown != self.taken_on;
        if clicked && !other {
            return (!matches!(drag, PaperDrag::Order(_))).then_some(ChartCommand::FlipPnl);
        }
        if other || self.shown == Some(None) {
            return Some(ChartCommand::Refuse(ClickRefusal::OtherAccount));
        }
        if resting_level(account, drag) == Some(price) {
            return None;
        }
        match drag {
            PaperDrag::Leg { owner, leg } | PaperDrag::CreateLeg { owner, leg } => {
                Some(ChartCommand::AmendLeg {
                    owner,
                    leg,
                    price: Some(price),
                })
            }
            PaperDrag::Order(id) => Some(ChartCommand::AmendOrder { id, price }),
            PaperDrag::Rung { order, index, leg } => Some(ChartCommand::AmendRung {
                order,
                index,
                leg,
                price: Some(price),
            }),
            PaperDrag::None | PaperDrag::Blocked | PaperDrag::CreatePending => None,
        }
    }
}
