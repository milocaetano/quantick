//! What the toolbar's TRADE group says this frame, decided in one read.
//!
//! The faces, hovers, the close label and the lock reason all hang on the
//! same size and risk read, taken once here so entries and reverse are locked
//! by one rule.

use quantick_engine::Side;
use quantick_trading::EntryKind;
use rust_decimal::Decimal;

use super::Desk;
use super::ticket::{ENTRY_FACE_MAX_CHARS, entry_face, entry_label};
use crate::PaperAccount;
use crate::account::REVERSE_WAITS;
use crate::order_gate::NO_ANSWER;
use crate::trading_lock::{Answer, LockRule, Reason};

// The toolbar paints these widths; they live beside the faces that fit them.
/// One TRADE button's own horizontal padding, in pixels.
const TRADE_BUTTON_PAD_PX: f32 = 16.0;
/// Estimated width of one strong glyph in a TRADE button, in pixels: upper
/// case and digits, wider than the average label glyph.
const TRADE_GLYPH_PX: f32 = 8.0;
/// The one width both entry buttons wear, in every position state, so a press
/// lands where it landed flat.
pub const TRADE_ENTRY_WIDTH_PX: f32 =
    TRADE_BUTTON_PAD_PX + ENTRY_FACE_MAX_CHARS as f32 * TRADE_GLYPH_PX;
/// Gap between two TRADE buttons, in pixels.
pub const TRADE_GAP_PX: f32 = 6.0;
/// Characters the close button shows before it cuts with `…`: room for
/// `× Close 999 SHORT`. The whole label is always in its hover.
const TRADE_CLOSE_FACE_CHARS: usize = 17;
/// The close button's fixed width, so the reverse beside it never moves on
/// a flip from LONG to SHORT or on a size change.
pub const TRADE_CLOSE_WIDTH_PX: f32 =
    TRADE_BUTTON_PAD_PX + TRADE_CLOSE_FACE_CHARS as f32 * TRADE_GLYPH_PX;
/// The reverse button's face.
pub const TRADE_REVERSE_LABEL: &str = "Reverse";
pub const TRADE_REVERSE_WIDTH_PX: f32 =
    TRADE_BUTTON_PAD_PX + TRADE_REVERSE_LABEL.len() as f32 * TRADE_GLYPH_PX;
/// TRADE's width in the collapse plan: the entry pair plus close and reverse,
/// reserved even flat, so nothing moves when a fill lands.
pub const W_TRADE: f32 =
    2.0 * TRADE_ENTRY_WIDTH_PX + TRADE_CLOSE_WIDTH_PX + TRADE_REVERSE_WIDTH_PX + 3.0 * TRADE_GAP_PX;

/// Why the entries are off while the kill switch is on, whatever day it is.
const KILL_SWITCH_ON: &str = "the kill switch is on - no entries until it is cleared";
/// Why the entries are off before the simulator has seen a price.
pub const NO_MARKET_YET: &str = "waiting for the first print - there is no market yet";

/// One entry button's words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryTexts {
    /// The fixed-width face: side and size only (`SELL 5`).
    pub face: String,
    /// The state-aware label (`SELL 5 (reverses to short 4)`), for surfaces
    /// with room for it.
    pub label: String,
    /// The hover: the label where it says more than the face, then the
    /// quantity and bracket details.
    pub hover: String,
}

/// The TRADE group's words for one frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TradeBar {
    /// Why the entries and the reverse are off, when they are: no market
    /// yet, the trading lock's rule, or the risk lock's own sentence. `None`
    /// enables them. An entry button reads [`Self::entry_block`].
    pub blocked: Option<String>,
    /// The side whose button stays live over the trading lock's refusal, as its
    /// order only reduces the open position.
    pub reducing: Option<Side>,
    /// Whether [`Self::blocked`] is the trading lock's: the buttons wear its
    /// padlock.
    pub rule_locked: bool,
    pub buy: EntryTexts,
    pub sell: EntryTexts,
    /// `Close 1 LONG` while a position is open; `None` removes the close
    /// and the reverse buttons.
    pub close: Option<String>,
    /// What the reverse button does, ending in its shortcut.
    pub reverse_hover: String,
    /// The read-only `orders → <account>` notice beside the group, while
    /// broker routes are offered; `None` paints nothing.
    pub notice: Option<crate::route::RouteNotice>,
}

impl TradeBar {
    /// Why `side`'s entry button is off, if it is.
    #[must_use]
    pub fn entry_block(&self, side: Side) -> Option<&str> {
        let blocked = self.blocked.as_deref();
        blocked.filter(|_| self.reducing != Some(side))
    }

    /// The group with the route's notice beside it.
    #[must_use]
    pub fn with_notice(mut self, notice: Option<crate::route::RouteNotice>) -> Self {
        self.notice = notice;
        self
    }
}

/// Why Breakeven is off: at or past the entry, the stop would move away
/// from the market and widen the risk.
pub const BREAKEVEN_NOT_IN_PROFIT: &str = "the stop can only move to entry while the position is in profit - below it, this would widen your risk";

/// What the open position's buttons may do now: the one answer the
/// toolbar, the Trading panel, the chart HUD and the position calls read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PositionActions {
    /// Why Reverse is off, when it is: it opens the other side, so whatever holds
    /// an entry holds it ([`TradeBar::blocked`]), and so does anything on its way.
    pub reverse_block: Option<String>,
    /// Close, Close 50% and Flatten only take exposure off, so nothing that holds
    /// an entry holds them. `false` only while flat.
    pub exits: bool,
    /// Where Breakeven puts the stop ([`Self::breakeven_stop`]); `None` while
    /// it is off.
    pub breakeven: Option<Decimal>,
    /// What Close 50% exits: half the open quantity, `None` while flat.
    pub close_half: Option<Decimal>,
}

impl PositionActions {
    #[must_use]
    pub fn reverse_ready(&self) -> bool {
        self.reverse_block.is_none()
    }

    /// Why Reverse is off, for its disabled hover; empty while it is on.
    #[must_use]
    pub fn reverse_hover(&self) -> &str {
        self.reverse_block.as_deref().unwrap_or_default()
    }

    /// The stop Breakeven moves the open position's to: its average entry,
    /// only while the last print has it in profit. With no fees simulated,
    /// break-even is the entry exactly.
    ///
    /// # Errors
    ///
    /// [`BREAKEVEN_NOT_IN_PROFIT`] while flat, unpriced, or not in profit.
    pub fn breakeven_stop(account: &PaperAccount) -> Result<Decimal, &'static str> {
        let venue = account.venue();
        let (Some(position), Some(mark)) = (venue.position(), venue.mark_price()) else {
            return Err(BREAKEVEN_NOT_IN_PROFIT);
        };
        (position.open_points(mark) > Decimal::ZERO)
            .then_some(position.avg_price)
            .ok_or(BREAKEVEN_NOT_IN_PROFIT)
    }
}

/// The trading lock's rule as an entry button says it, refused or warned.
fn rule_sentence(refusal: &Reason) -> String {
    // A losing run or the trader makes a pause: the sentence says which.
    if refusal.rule.id == LockRule::Pause.id() {
        return format!("pause - {}", refusal.sentence);
    }
    format!("{} rule - {}", refusal.rule.name, refusal.sentence)
}

/// Why a press that opens a position - an entry, or Reverse - is refused
/// now, if it is: the broker's block first, then no market, then the
/// trading lock's rule (`standing`), then the kill switch, whose own rule ends
/// with the day it tripped on, then the risk lock in its own sentence.
fn opening_block(
    account: &PaperAccount,
    standing: &Answer,
    locked: bool,
    sentence: impl FnOnce() -> String,
    plan: Option<String>,
) -> Option<String> {
    if let Some(block) = account.entry_block() {
        Some(block.to_owned())
    } else if !account.ready() {
        Some(NO_MARKET_YET.to_owned())
    } else if let Answer::Refuse(refusal) = standing {
        Some(if refusal.rule == NO_ANSWER {
            refusal.sentence.clone()
        } else {
            format!("locked by your {}", rule_sentence(refusal))
        })
    } else if account.halted() {
        Some(KILL_SWITCH_ON.to_owned())
    } else if locked {
        Some(format!("the risk lock is on - {}", sentence()))
    } else {
        plan
    }
}

/// Why Reverse alone is off now: [`REVERSE_WAITS`].
fn reverse_waits(account: &PaperAccount) -> Option<&'static str> {
    account.reverse_waits().then_some(REVERSE_WAITS)
}

impl Desk {
    /// What the open position's buttons may do now. See [`PositionActions`].
    #[must_use]
    pub fn position_actions(&self, account: &PaperAccount) -> PositionActions {
        let position = account.venue().position();
        let (state, locked) = self.risk_report(account);
        let standing = account.entry_standing();
        // A reversal opens the size held, the other way.
        let broken = position.and_then(|open| {
            let mark = account.mark_price().unwrap_or_default();
            account.plan_error(open.side.opposite(), mark, open.quantity)
        });
        let locked = locked && broken.is_none();
        let plan = broken.map(|error| account.plan_sentence(error));
        PositionActions {
            reverse_block: opening_block(account, &standing, locked, || state.sentence(), plan)
                .or_else(|| reverse_waits(account).map(str::to_owned)),
            exits: position.is_some(),
            breakeven: PositionActions::breakeven_stop(account).ok(),
            close_half: position.map(|open| (open.quantity / Decimal::TWO).normalize()),
        }
    }

    /// [`Self::trade_bar`] as the ticket's own pair wears it: armed for a
    /// limit or stop, an unusable exit plan holds the reducing side too.
    #[must_use]
    pub fn ticket_bar(&self, account: &PaperAccount) -> TradeBar {
        let mut bar = self.trade_bar(account, "");
        let rests = self.ticket.order_type != EntryKind::Market;
        let mark = account.mark_price().unwrap_or_default();
        let quantity = self.ticket.quantity_preview().unwrap_or(Decimal::ONE);
        let broken = |side| {
            let env = self.account_env(account, side, mark);
            account
                .exit_refusal(side, mark, Some(quantity), true, &env)
                .is_some()
        };
        if rests && bar.reducing.is_some_and(broken) {
            bar.reducing = None;
        }
        bar
    }

    /// The TRADE group's words, from one risk read. `reverse_key` is the reverse
    /// shortcut as the host spells it (`Shift+R`).
    #[must_use]
    pub fn trade_bar(&self, account: &PaperAccount, reverse_key: &str) -> TradeBar {
        let (state, locked) = self.risk_report(account);
        let quantity = state
            .derived_quantity()
            .or_else(|| self.ticket.quantity_preview());
        let standing = account.entry_standing();
        // The toolbar and keys send at the market; the ticket's limit and stop rest.
        let plan = [Side::Buy, Side::Sell].into_iter().find_map(|side| {
            let mark = account.mark_price().unwrap_or_default();
            let env = self.account_env(account, side, mark);
            account.exit_refusal(side, mark, quantity, false, &env)
        });
        // A plan that cannot be used leaves no stop to size a risk against.
        let locked = locked && plan.is_none();
        let blocked = opening_block(
            account,
            &standing,
            locked,
            || state.sentence(),
            plan.clone(),
        );
        let rule_locked = blocked.is_some()
            && account.entry_block().is_none()
            && account.ready()
            && matches!(standing, Answer::Refuse(_));
        let warning = match &standing {
            Answer::Warn(warning) => format!("lock warning - your {}\n", rule_sentence(warning)),
            _ => String::new(),
        };
        let position = account.venue().position();
        // The trading lock's refusal alone lets a reducing press go: the broker,
        // the market, the kill switch and the risk lock hold it too.
        let lock_alone = blocked.is_some()
            && opening_block(account, &Answer::Pass, locked, String::new, None).is_none();
        let reduces = |side: Side| {
            let mark = account.mark_price().unwrap_or_default();
            let env = self.account_env(account, side, mark);
            let sent = account.risk_state(side, mark, &env).derived_quantity();
            // The larger of the size shown and the size a press would send.
            sent.or_else(|| self.ticket.quantity_preview())
                .zip(quantity)
                .is_some_and(|(sent, shown)| account.only_reduces(side, sent.max(shown)))
        };
        let reducing = [Side::Buy, Side::Sell]
            .into_iter()
            .find(|side| lock_alone && reduces(*side));
        let texts = |side: Side| {
            let face = entry_face(side, quantity);
            let label = entry_label(side, quantity, position);
            let details = self.entry_hover(account, side);
            let hover = if label == face {
                format!("{warning}{details}")
            } else {
                format!("{warning}{label}\n{details}")
            };
            EntryTexts { face, label, hover }
        };
        TradeBar {
            blocked,
            reducing,
            rule_locked,
            buy: texts(Side::Buy),
            sell: texts(Side::Sell),
            close: account.close_button_label(),
            reverse_hover: reverse_waits(account).map_or_else(
                || {
                    format!(
                        "reverse the open simulated position: one market order closes it and \
                         opens the same size the other way at the next print · {reverse_key}"
                    )
                },
                str::to_owned,
            ),
            notice: None,
        }
    }
}
