//! Clearing the kill switch by hand: the row under its red line, and the
//! press held on it.
//!
//! Orders can go again after it, so whatever is not one unbroken press on a
//! row that may be held ends the hold, and only a new press begins another.

use quantick_trading::{BrokerVenue, LinkState};

use super::kill_notice::KillState;
use super::sheet::{AccountRow, RouteTone, RowGesture, RowState};
use super::{AccountKey, HOLD_TO_ARM_MS, RoutePress};

/// The longest two reports of a held row may lie apart, in milliseconds: over
/// a longer gap nobody saw whether the button stayed down.
const HOLD_GAP_MS: i64 = 250;

pub(super) const CLOSING: &str = "Not yet: positions are still being closed.";
pub(super) const MAY_FILL: &str = "Not yet: a close may still fill. Check the terminal.";
pub(super) const NOT_KNOWN: &str =
    "Not yet: what is open at the broker is not known. Check the terminal.";
pub(super) const NO_LINK: &str = "Not yet: there is no link with the broker.";
pub(super) const OTHER_ACCOUNT: &str = "Log in to that account first: it is not confirmed flat.";
/// A halt for no account closes nothing, so it never ends by itself.
pub(super) const NO_ACCOUNT: &str =
    "Press the kill switch again on this account, which closes its open positions and locks the day, then clear it.";

/// Why the switch may not be cleared while `state` is what stands, if it may
/// not. Another account the halt is for too is left to the bridge: only it
/// knows whether it saw that one flat.
pub(super) fn refusal(
    state: KillState,
    venue: Option<&dyn BrokerVenue>,
    sims_open: bool,
) -> Option<&'static str> {
    match state {
        KillState::Today | KillState::Flat | KillState::NothingOpen | KillState::LeftOpen => None,
        KillState::Closing | KillState::NotClosed => {
            let open = sims_open || venue.is_some_and(open_there);
            Some(if open { CLOSING } else { MAY_FILL })
        }
        KillState::OtherAccount => Some(OTHER_ACCOUNT),
        KillState::NotConfirmed | KillState::NotKnown => {
            let up = venue.is_some_and(|venue| venue.link_state() == LinkState::Up);
            Some(if up { NOT_KNOWN } else { NO_LINK })
        }
    }
}

/// Said beside [`OTHER_ACCOUNT`] while something is open where the switch
/// closes nothing.
pub(super) const OPEN_HERE: &str = "Something of quantick's is open on the account logged in. The kill switch does not close it: close it yourself.";

/// Whether something of quantick's own is open at the broker, on any symbol.
pub(super) fn open_there(venue: &dyn BrokerVenue) -> bool {
    venue.position().is_some()
        || !venue.working_orders().is_empty()
        || venue.kill_bridge().open_elsewhere
}

/// What to do about an account nobody can log in to any more. The file holds
/// the switch for every account, so none may have anything open.
pub(super) fn way_out(halt_file: &std::path::Path) -> String {
    format!(
        "An account that can no longer be logged in to: ask its broker that nothing is open there. When every other account here has nothing open too, close quantick and delete {}.",
        halt_file.display()
    )
}

/// What to do about a halt of an earlier run while no broker answers.
pub(super) fn never_started(halt_file: &std::path::Path) -> String {
    format!(
        "If the plugin never starts: check the broker's own terminal, close quantick and delete {}.",
        halt_file.display()
    )
}

/// The row: off with why, or to be held.
pub(super) fn row(refused: Option<&str>) -> AccountRow {
    AccountRow {
        title: "Hold to clear the kill switch".to_owned(),
        hint: refused.map_or("keep pressed 1 s", |_| "").to_owned(),
        subs: refused.into_iter().map(str::to_owned).collect(),
        state: if refused.is_some() {
            RowState::Off
        } else {
            RowState::Enabled
        },
        tone: RouteTone::Real,
        gesture: RowGesture::None,
        progress: None,
    }
}

impl AccountRow {
    /// What the pointer asks of the kill switch's row this frame. `pressed`:
    /// the button went down on it in this very frame; `held`: it is still down
    /// there. Nothing is asked of a row that is off.
    #[must_use]
    pub fn clear_press(&self, pressed: bool, held: bool) -> Option<RoutePress> {
        let fresh = pressed && held;
        (held && self.state != RowState::Off).then_some(RoutePress::HoldToClear { fresh })
    }
}

/// The press on the row, while it lasts.
#[derive(Debug, Default)]
pub(super) struct ClearHold(Option<Held>);

#[derive(Debug)]
struct Held {
    since: i64,
    last: i64,
    /// Reported since the last frame.
    seen: bool,
    /// The account it began on.
    account: Option<AccountKey>,
}

impl ClearHold {
    /// The row reports the button down on it: `fresh` begins a hold. Answers
    /// whether it has lasted.
    pub(super) fn report(&mut self, fresh: bool, account: Option<AccountKey>, now: i64) -> bool {
        if fresh {
            self.0 = Some(Held {
                since: now,
                last: now,
                seen: true,
                account,
            });
            return false;
        }
        let Some(mut held) = self.0.take() else {
            return false;
        };
        let unbroken = (0..=HOLD_GAP_MS).contains(&now.saturating_sub(held.last));
        if !unbroken || held.account != account {
            return false;
        }
        (held.last, held.seen) = (now, true);
        let lasted = now.saturating_sub(held.since) >= HOLD_TO_ARM_MS;
        self.0 = (!lasted).then_some(held);
        lasted
    }

    /// One frame: a row that reported nothing since the last one is let go, or
    /// was not painted.
    pub(super) fn frame(&mut self) {
        self.0.take_if(|held| !std::mem::take(&mut held.seen));
    }

    pub(super) fn end(&mut self) {
        self.0 = None;
    }

    /// How far it has come, `0..=1`.
    pub(super) fn progress(&self) -> Option<f32> {
        let held = self.0.as_ref()?;
        Some((held.last.saturating_sub(held.since) as f32 / HOLD_TO_ARM_MS as f32).min(1.0))
    }
}
