//! The Discipline window and the banner of the rules file over the trading lock:
//! the open draft, and what Save, Lock now, Restore and the buttons of a lock
//! script's question send as the trader's hand.
//!
//! Contract: a window with a control access to sign a call with sends the call,
//! and its refusal is final. Only one without changes the lock itself; that
//! leaves no journal row, for the journal and the name it signs with are the
//! control access's own. What an edit decides is `quantick_paper::trading_lock`'s,
//! what an answer makes of the draft `quantick_ui_model::discipline`'s, so
//! `ui-egui` only paints.
//! Owner: `quantick-shell-runtime`.

use quantick_control_handlers::lend::{Family, Lend};
use quantick_control_handlers::notify::{self, Notify};
use quantick_control_handlers::trade::Paper;
use quantick_control_handlers::{plugin_notice, trade_lock};
use quantick_control_wire::command::Invoke;
use quantick_paper::error::PaperError;
use quantick_paper::plugin_api::notices::Reply;
use quantick_paper::route::Actor;
use quantick_paper::trading_lock::LockHandle;
use quantick_session::tab_shell::TabShell;
use quantick_ui_model::discipline::{Change, NOT_RESTORED, RESTORE_UNREAD, RulesForm};
use quantick_ui_model::error::ModelError;

use crate::hand_calls::{Hand, toast_refusal};
use crate::workspace_owners::{HandChrome, WorkspaceOwners};

/// What the window and the banner keep between frames.
#[derive(Default)]
pub struct LockWindow {
    /// The draft, while the window is up.
    pub form: Option<RulesForm>,
    /// Why the last Restore was refused.
    pub restore_refused: Option<String>,
}

impl Family for LockWindow {
    type Lent<'a> = RulesDesk<'a>;
}

/// The window's state for one act, the lock it is over, and whether there is a
/// control access to send a call through.
pub struct RulesDesk<'a> {
    pub window: &'a mut LockWindow,
    pub lock: LockHandle,
    pub signs: bool,
}

impl<'a, S: TabShell + 'static, C: HandChrome> From<WorkspaceOwners<'a, S, C>> for RulesDesk<'a> {
    fn from(mut owners: WorkspaceOwners<'a, S, C>) -> Self {
        let access = owners.chrome.hand_seat().as_ref();
        RulesDesk {
            signs: access.is_some_and(|access| access.seat().identity().is_some()),
            lock: owners.runtime.lock.handle.clone(),
            window: &mut owners.runtime.lock_window,
        }
    }
}

/// The host the window's acts run against.
pub trait LockHand: Hand + Lend<Notify> + Lend<LockWindow> {}
impl<H: Hand + Lend<Notify> + Lend<LockWindow> + ?Sized> LockHand for H {}

fn desk<H: LockHand + ?Sized>(host: &mut H) -> RulesDesk<'_> {
    Lend::<LockWindow>::lend(host)
}

/// Open the window on the next session's rules.
pub fn open<H: LockHand + ?Sized>(host: &mut H) {
    let RulesDesk { window, lock, .. } = desk(host);
    window.form = Some(RulesForm::open(&lock));
}

/// Once the window was painted: send what its Lock now, and with `save` its Save,
/// asked for. A save that was taken closes it.
pub fn settle<H: LockHand + ?Sized>(host: &mut H, save: bool) {
    let RulesDesk { window, lock, .. } = desk(host);
    let Some(mut form) = window.form.take() else {
        return;
    };
    if std::mem::take(&mut form.edited) {
        window.restore_refused = None;
    }
    if std::mem::take(&mut form.lock_now) {
        let answer = host.invoke(trade_lock::lock_now());
        _ = toast_refusal(host, answer);
    }
    let saved = save
        && form.save(&lock, |rules| {
            let call = trade_lock::set_rules(rules.clone());
            send(host, call, |_| lock.set_rules(rules))
        });
    if !saved {
        desk(host).window.form = Some(form);
    }
}

/// The banner's Restore. An open draft takes the rules put back; a refusal stays
/// on the banner.
pub fn restore<H: LockHand + ?Sized>(host: &mut H) {
    let lock = desk(host).lock;
    let change = Change::of(&lock, || {
        send(host, trade_lock::restore(), |_| {
            lock.restore_last_good(Actor::Trader)
        })
    });
    if change == Change::Unread {
        notify::toast(host, RESTORE_UNREAD.to_owned());
    }
    let window = desk(host).window;
    if let Change::Refused(why) = change {
        window.restore_refused = Some(format!("{NOT_RESTORED}: {why}"));
    } else if let Some(form) = &mut window.form {
        *form = RulesForm::open(&lock);
    }
}

/// The trader pressed a button of the strip's `question`: `plugin.notice.answer`.
pub fn answer<H: LockHand + Lend<Paper> + ?Sized>(host: &mut H, question: &str, yes: bool) {
    let sent = send(host, plugin_notice::answer(question, yes), |host| {
        let reply = if yes { Reply::Yes } else { Reply::No };
        let mut paper = Lend::<Paper>::lend(host);
        // Without a chart no strip asks.
        (paper.active_desk_mut()).map_or(Ok(()), |desk| desk.answer_lock_question(question, reply))
    });
    if let Err(why) = sent {
        notify::toast(host, why.to_string());
    }
}

/// Send `call` as the trader's hand, or run `by_hand` in a window that cannot.
fn send<H: LockHand + ?Sized>(
    host: &mut H,
    call: Invoke,
    by_hand: impl FnOnce(&mut H) -> Result<(), PaperError>,
) -> Result<(), ModelError> {
    if desk(host).signs {
        let answer = host.invoke(call);
        return answer
            .map(drop)
            .map_err(|refused| ModelError::host(refused.message));
    }
    by_hand(host).map_err(|error| ModelError::invalid(error.to_string()))
}

#[cfg(test)]
#[path = "lock_window_tests.rs"]
mod tests;
