//! The control-handlers crate through its public API only: a host of the
//! test's own docks the notify family into the public action registry, and a
//! typed call is dispatched the way the window dispatches one. No private
//! item and no `test-support` fake is used, so the file holds the contract an
//! embedding application relies on.
#![allow(clippy::expect_used, clippy::panic)]

use std::time::Duration;

use quantick_control::envelope::{ActorContext, ActorKind};
use quantick_control::error::codes;
use quantick_control::id::{ConnectionId, PrincipalId, RequestId};
use quantick_control::limits::CONTROL_RUNTIME_ID_BYTES;
use quantick_control::wire::WireU64;
use quantick_control_handlers::JournalAccess;
use quantick_control_handlers::lend::Lend;
use quantick_control_handlers::notify::{self, Attention, Notify};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::journal::NewEvent;
use quantick_control_wire::notify::{
    AgentPopup, NOTIFICATION_EVENT_KIND, POPUP_CAPABILITY_ID, SOUND_CAPABILITY_ID,
    TOAST_CAPABILITY_ID,
};
use serde_json::json;

/// A window of the test's own: the lanes a notification can land on.
#[derive(Default)]
struct Window {
    popups: Vec<AgentPopup>,
    toasts: Vec<String>,
    speaker_refusal: Option<String>,
}

impl Lend<Notify> for Window {
    fn lend(&mut self) -> Box<dyn Attention + '_> {
        Box::new(self)
    }
}

impl Attention for &mut Window {
    fn show_popup(&mut self, popup: AgentPopup) {
        self.popups.push(popup);
    }
    fn show_toast(&mut self, message: String) {
        self.toasts.push(message);
    }
    fn sound_alert(&mut self) -> Option<String> {
        self.speaker_refusal.clone()
    }
}

/// The control access a call runs in: a budget of notifications and the
/// events the call journaled.
struct Access {
    budget: usize,
    events: Vec<NewEvent>,
}

impl JournalAccess for Access {
    fn record_event(&mut self, event: NewEvent) -> WireU64 {
        self.events.push(event);
        WireU64::new(self.events.len() as u64)
    }
    fn now_unix_ms(&self) -> i64 {
        0
    }
    fn recorded_actor(&self) -> Option<(ActorKind, &str)> {
        None
    }
    fn allow_notification(&mut self, _actor: &ActorContext) -> Result<(), Duration> {
        match self.budget.checked_sub(1) {
            Some(left) => {
                self.budget = left;
                Ok(())
            }
            None => Err(Duration::from_secs(2)),
        }
    }
}

fn assistant() -> ActorContext {
    ActorContext {
        actor_kind: ActorKind::Agent,
        principal_id: PrincipalId::from_bytes([1; CONTROL_RUNTIME_ID_BYTES]),
        client_name: "an assistant".to_owned(),
        connection_id: ConnectionId::from_bytes([2; CONTROL_RUNTIME_ID_BYTES]),
        request_id: RequestId::new("request-1").expect("a literal request id"),
        reason: None,
        requested_at_unix_ms: 0,
    }
}

fn registry() -> ActionRegistry<Window, Access> {
    let mut registry = ActionRegistry::new();
    notify::register(&mut registry).expect("the notify family docks");
    registry
}

/// The family docks three capabilities, each findable by its id and version.
#[test]
fn the_notify_family_docks_a_popup_a_toast_and_a_sound() {
    let registry = registry();
    for id in [
        POPUP_CAPABILITY_ID,
        TOAST_CAPABILITY_ID,
        SOUND_CAPABILITY_ID,
    ] {
        assert!(registry.lookup(id, 1).is_some(), "{id} is registered");
    }
    assert_eq!(registry.descriptors().count(), 3);
    assert!(registry.lookup("notify.nothing", 1).is_none());
}

/// A toast dispatched by capability id lands on the window's lane with its
/// author named, is journaled once, and answers what was shown.
#[test]
fn a_toast_call_reaches_the_window_and_the_journal() {
    let registry = registry();
    let (mut window, mut access) = (
        Window::default(),
        Access {
            budget: 1,
            events: Vec::new(),
        },
    );
    let action = registry.lookup(TOAST_CAPABILITY_ID, 1).expect("docked");
    let answer = (action.handler)(
        &mut window,
        &mut access,
        &assistant(),
        &json!({ "message": "the bid is thin" }),
    )
    .expect("a toast within budget is raised");

    assert_eq!(answer["raised"], true);
    assert_eq!(window.toasts, ["the bid is thin — an assistant (agent)"]);
    assert_eq!(access.events.len(), 1);
    assert_eq!(access.events[0].kind.as_str(), NOTIFICATION_EVENT_KIND);
    assert_eq!(access.events[0].payload["channel"], "toast");
}

/// A spent budget is refused as backpressure before anything is shown or
/// journaled; a sound the speaker cannot make is an answer, not an error.
#[test]
fn a_spent_budget_is_refused_and_an_unavailable_sound_is_reported() {
    let registry = registry();
    let mut window = Window {
        speaker_refusal: Some("no audio output device".to_owned()),
        ..Window::default()
    };
    let mut access = Access {
        budget: 1,
        events: Vec::new(),
    };
    let toast = registry.lookup(TOAST_CAPABILITY_ID, 1).expect("docked");
    let sound = registry.lookup(SOUND_CAPABILITY_ID, 1).expect("docked");
    let who = assistant();
    let payload = json!({ "message": "listen" });

    let heard = (sound.handler)(&mut window, &mut access, &who, &payload)
        .expect("a refused sound is an answer");
    assert_eq!(heard["raised"], false);
    assert_eq!(heard["unavailable_reason"], "no audio output device");

    let refused =
        (toast.handler)(&mut window, &mut access, &who, &payload).expect_err("the budget is spent");
    assert_eq!(refused.code.as_str(), codes::BACKPRESSURE);
    assert!(refused.retryable);
    assert!(window.toasts.is_empty(), "nothing shown after the refusal");
    assert_eq!(access.events.len(), 1, "only the sound was journaled");
}
