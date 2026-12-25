//! Book capture walked against a recording tab: every command sent and every
//! tape commit written down in order.

use super::*;

/// One thing book capture asked of the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Call {
    Send(BookCommand),
    SetEnabled(bool, u64),
    AcceptRestart(u64),
    RejectRestart(&'static str),
}

/// A tab whose channel answers `delivery` and whose tape commits are recorded.
struct Owners {
    capturing: bool,
    session_asked: bool,
    epoch: u64,
    delivery: Delivery,
    calls: Vec<Call>,
}

impl Owners {
    fn new(capturing: bool, delivery: Delivery) -> Self {
        Self {
            capturing,
            // A capturing tab has asked its session, until a reattach.
            session_asked: capturing,
            epoch: 0,
            delivery,
            calls: Vec::new(),
        }
    }
}

impl BookOwners for Owners {
    fn capturing(&self) -> bool {
        self.capturing
    }
    fn epoch(&mut self) -> &mut u64 {
        &mut self.epoch
    }
    fn session_asked(&mut self) -> &mut bool {
        &mut self.session_asked
    }
    fn send(&mut self, command: BookCommand) -> Delivery {
        self.calls.push(Call::Send(command));
        self.delivery
    }
    fn set_enabled(&mut self, enabled: bool, generation: u64) {
        self.capturing = enabled;
        self.calls.push(Call::SetEnabled(enabled, generation));
    }
    fn accept_restart(&mut self, generation: u64) {
        self.calls.push(Call::AcceptRestart(generation));
    }
    fn reject_restart(&mut self, reason: &'static str) {
        self.calls.push(Call::RejectRestart(reason));
    }
}

fn facts(supported: bool) -> BookFacts<'static> {
    BookFacts {
        supported,
        feed: "feed",
        symbol: "TEST",
    }
}

const FIRST: u64 = BOOK_GENERATION_STRIDE;

#[test]
fn an_unsupported_feed_sends_nothing_and_leaves_capture_alone() {
    for enabled in [true, false] {
        let mut owners = Owners::new(false, Delivery::Sent);
        request(facts(false), enabled, &mut owners);
        ensure(facts(false), &mut owners);
        assert!(owners.calls.is_empty(), "enabled={enabled}");
        assert_eq!(owners.epoch, 0, "no generation is burnt; enabled={enabled}");
    }
}

#[test]
fn ensure_is_free_while_capturing() {
    let mut owners = Owners::new(true, Delivery::Sent);
    ensure(facts(true), &mut owners);
    assert!(owners.calls.is_empty());
    assert_eq!(owners.epoch, 0);
}

#[test]
fn a_reattached_session_is_asked_for_the_book_again_without_resetting_the_tape() {
    let mut owners = Owners::new(true, Delivery::Sent);
    owners.session_asked = false; // a reconnect attached a new feed session
    ensure(facts(true), &mut owners);
    ensure(facts(true), &mut owners);
    assert_eq!(
        owners.calls,
        [Call::Send(BookCommand::SetCapture {
            enabled: true,
            initial_generation: FIRST,
        })],
        "asked once, and the recording tape is left as it is"
    );
}

#[test]
fn a_tape_that_lost_its_book_makes_a_streaming_session_send_a_snapshot() {
    let mut owners = Owners::new(false, Delivery::Sent);
    owners.session_asked = true;
    ensure(facts(true), &mut owners);
    assert_eq!(
        owners.calls,
        [
            Call::Send(BookCommand::Restart {
                initial_generation: FIRST,
            }),
            Call::SetEnabled(true, FIRST),
        ]
    );
}

#[test]
fn a_queued_command_commits_the_tape_with_its_generation() {
    let mut owners = Owners::new(false, Delivery::Sent);
    ensure(facts(true), &mut owners);
    request(facts(true), false, &mut owners);
    assert_eq!(
        owners.calls,
        [
            Call::Send(BookCommand::SetCapture {
                enabled: true,
                initial_generation: FIRST,
            }),
            Call::SetEnabled(true, FIRST),
            Call::Send(BookCommand::SetCapture {
                enabled: false,
                initial_generation: 2 * FIRST,
            }),
            Call::SetEnabled(false, 2 * FIRST),
        ]
    );
}

#[test]
fn a_full_or_closed_channel_keeps_the_current_capture() {
    for delivery in [Delivery::Busy, Delivery::Gone] {
        let mut owners = Owners::new(true, delivery);
        request(facts(true), false, &mut owners);
        assert_eq!(
            owners.calls,
            [Call::Send(BookCommand::SetCapture {
                enabled: false,
                initial_generation: FIRST,
            })],
            "{delivery:?}"
        );
        assert!(owners.capturing, "{delivery:?}");
        assert_eq!(owners.epoch, 1, "the generation is burnt; {delivery:?}");
    }
}

#[test]
fn each_generation_clears_the_previous_epochs_stride() {
    let mut epoch = 0;
    assert_eq!(next_generation(&mut epoch), BOOK_GENERATION_STRIDE);
    assert_eq!(next_generation(&mut epoch), 2 * BOOK_GENERATION_STRIDE);
    assert_eq!(epoch, 2);
    let mut last = u64::MAX;
    assert_eq!(
        next_generation(&mut last),
        u64::MAX,
        "saturates, never wraps"
    );
}

#[test]
fn a_restart_is_accepted_only_when_queued_and_rejected_with_its_reason() {
    // (delivery, the tape's commit)
    let rows = [
        (Delivery::Sent, Call::AcceptRestart(FIRST)),
        (Delivery::Busy, Call::RejectRestart("command_channel_full")),
        (
            Delivery::Gone,
            Call::RejectRestart("command_channel_closed"),
        ),
    ];
    for (delivery, commit) in rows {
        let mut owners = Owners::new(true, delivery);
        restart(facts(true), &mut owners);
        assert_eq!(
            owners.calls,
            [
                Call::Send(BookCommand::Restart {
                    initial_generation: FIRST,
                }),
                commit,
            ],
            "{delivery:?}"
        );
    }
}

#[test]
fn no_restart_while_not_capturing() {
    let mut owners = Owners::new(false, Delivery::Sent);
    restart(facts(true), &mut owners);
    assert!(owners.calls.is_empty());
    assert_eq!(owners.epoch, 0);
}
