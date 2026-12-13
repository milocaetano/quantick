use super::*;

#[test]
fn silence_gets_a_grace_period_before_the_first_launch() {
    let mut sup = Autostart::new(5);
    assert_eq!(sup.poll(false), Action::Grace);
    assert_eq!(sup.poll(false), Action::Launch { attempt: 1 });
}

#[test]
fn a_bridge_that_arrives_during_the_grace_is_watched_not_raced() {
    let mut sup = Autostart::new(5);
    assert_eq!(sup.poll(false), Action::Grace);
    assert_eq!(sup.poll(true), Action::Watch { announce: true });
}

#[test]
fn watching_announces_once_per_episode() {
    let mut sup = Autostart::new(5);
    assert_eq!(sup.poll(true), Action::Watch { announce: true });
    assert_eq!(sup.poll(true), Action::Watch { announce: false });
    assert_eq!(sup.poll(true), Action::Watch { announce: false });
    // The bridge goes away and comes back: a new episode announces again.
    assert_eq!(sup.poll(false), Action::Grace);
    assert_eq!(sup.poll(true), Action::Watch { announce: true });
}

#[test]
fn a_failed_launch_backs_off_and_retries_without_a_second_grace() {
    let mut sup = Autostart::new(5);
    assert_eq!(sup.poll(false), Action::Grace);
    assert_eq!(sup.poll(false), Action::Launch { attempt: 1 });
    assert_eq!(sup.bridge_down(), Action::Backoff);
    assert_eq!(sup.poll(false), Action::Launch { attempt: 2 });
    assert_eq!(sup.bridge_down(), Action::Backoff);
    assert_eq!(sup.poll(false), Action::Launch { attempt: 3 });
}

#[test]
fn consecutive_failures_spend_the_budget_and_give_up() {
    let mut sup = Autostart::new(2);
    assert_eq!(sup.poll(false), Action::Grace);
    assert_eq!(sup.poll(false), Action::Launch { attempt: 1 });
    assert_eq!(sup.bridge_down(), Action::Backoff);
    assert_eq!(sup.poll(false), Action::Launch { attempt: 2 });
    assert_eq!(sup.bridge_down(), Action::Backoff);
    // Spent: even a bridge that shows up now is not watched — the loop
    // has ended, as it always did.
    assert_eq!(sup.poll(true), Action::GiveUp);
    assert_eq!(sup.poll(false), Action::GiveUp);
}

#[test]
fn a_bridge_that_connects_resets_the_budget_and_rearms_the_grace() {
    let mut sup = Autostart::new(2);
    assert_eq!(sup.poll(false), Action::Grace);
    assert_eq!(sup.poll(false), Action::Launch { attempt: 1 });
    assert_eq!(sup.bridge_down(), Action::Backoff);
    // The terminal came back and our retry connected.
    assert_eq!(sup.poll(true), Action::Watch { announce: true });
    // Lost again at lunchtime: grace first, then a full budget.
    assert_eq!(sup.poll(false), Action::Grace);
    assert_eq!(sup.poll(false), Action::Launch { attempt: 1 });
    assert_eq!(sup.bridge_down(), Action::Backoff);
    assert_eq!(sup.poll(false), Action::Launch { attempt: 2 });
}

#[test]
fn a_zero_budget_gives_up_at_once() {
    assert_eq!(Autostart::new(0).poll(false), Action::GiveUp);
}
