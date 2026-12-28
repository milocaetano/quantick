use super::*;

fn bind(message: &str) -> ListenerExit {
    ListenerExit::BindFailed {
        message: message.to_owned(),
    }
}

#[test]
fn a_port_that_stays_taken_is_reported_once_and_retried_every_time() {
    let mut listener = Listener::default();
    assert_eq!(
        listener.exited(bind("in use")),
        AfterExit::RetryBind { report: true }
    );
    assert_eq!(
        listener.exited(bind("in use")),
        AfterExit::RetryBind { report: false }
    );
    assert_eq!(
        listener.exited(bind("in use")),
        AfterExit::RetryBind { report: false }
    );
}

#[test]
fn a_different_bind_error_is_reported_again() {
    let mut listener = Listener::default();
    let _ = listener.exited(bind("in use"));
    assert_eq!(
        listener.exited(bind("access denied")),
        AfterExit::RetryBind { report: true }
    );
}

#[test]
fn a_status_between_failures_rearms_the_report() {
    let mut listener = Listener::default();
    let _ = listener.exited(bind("in use"));
    listener.status_seen();
    assert_eq!(
        listener.exited(bind("in use")),
        AfterExit::RetryBind { report: true }
    );
}

#[test]
fn a_listener_that_finished_or_panicked_is_never_restarted() {
    let mut listener = Listener::default();
    assert_eq!(
        listener.exited(ListenerExit::Finished),
        AfterExit::ServeUntilGone
    );
    assert_eq!(
        listener.exited(ListenerExit::Panicked),
        AfterExit::ServeUntilGone
    );
}

#[test]
fn a_refused_address_is_never_retried() {
    assert_eq!(
        Listener::default().exited(ListenerExit::Refused),
        AfterExit::ServeUntilGone
    );
}
