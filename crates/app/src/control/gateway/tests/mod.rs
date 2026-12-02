// The `gateway.rs` unit tests, kept as two child modules of `crate::control::gateway`.
//
// They stay inside the crate rather than moving to `crates/app/tests/`: an
// integration test is a separate crate and sees only `quantick-app`'s public
// API, while these reach `ControlAccess`'s private items and the private
// `GatewayOptions`. A child module sees its ancestor's private items, so the
// split costs no widened visibility in production code.
//
// The one `use super::*` below binds `gateway.rs`'s scope here, and each nested
// module's own `use super::*` reaches it in one further hop: a child sees an
// ancestor's private bindings, glob-imported ones included. So the scope inside
// both modules is the scope they had while they lived in `gateway.rs`.
//
// Both carry a `_tests` suffix. Siblings glob each other in through the same
// `use super::*`, and a module named `tests` would be a name every future
// sibling has to step around; the suffix is the convention `app/tests/` settled
// on for the same reason.

use std::sync::atomic::AtomicUsize;

use super::*;
use quantick_control::limits::CONTROL_MAX_CONNECTIONS;
// Three server-thread helpers the tests exercise directly. The host does not
// call all three, so they are named here rather than re-bound in `gateway.rs`
// only to be seen from a test.
use super::server::{activity_status_high_watermark, drain_bounded_since};

mod gateway_tests {
    use super::*;

    /// A directory that does not exist yet — the only caller asserts exactly
    /// that — inside this thread's own scratch folder, which is removed when
    /// the thread ends whether or not anything ever created it.
    fn unique_test_directory(name: &str) -> PathBuf {
        static NEXT_DIRECTORY: AtomicUsize = AtomicUsize::new(1);
        crate::scratch::thread_dir("control-gateway").join(format!(
            "{name}-{}",
            NEXT_DIRECTORY.fetch_add(1, Ordering::Relaxed)
        ))
    }

    #[test]
    fn empty_discovery_returns_a_next_step_without_creating_or_starting_anything() {
        let directory = unique_test_directory("empty-discovery");
        assert!(!directory.exists());

        let discovery = quantick_control_local::client::discover_in(
            &directory,
            &quantick_control_local::client::ConnectOptions::observer(
                "gateway unit test",
                "0.0.0",
                BTreeSet::new(),
            ),
        )
        .unwrap();
        assert!(discovery.clients.is_empty());
        assert!(discovery.issues.is_empty());
        assert!(!discovery.next_steps.is_empty());
        assert!(!directory.exists());

        let error = discovery.select(None).unwrap_err();
        assert_eq!(error.code.as_str(), codes::INSTANCE_GONE);
        assert!(!error.context.next_steps.is_empty());
        assert!(!directory.exists());
    }

    #[test]
    fn one_frame_never_drains_more_than_the_reviewed_request_ceiling() {
        let (sender, receiver) = bounded(CONTROL_UI_MAX_REQUESTS_PER_FRAME + 2);
        for value in 0..(CONTROL_UI_MAX_REQUESTS_PER_FRAME + 2) {
            sender.send(value).unwrap();
        }
        let mut handled = Vec::new();
        // A start in the future reads as zero elapsed: the budget cannot
        // interfere, so this proves the count ceiling alone, whatever the
        // scheduler does to the test thread.
        let observation = drain_bounded_since(
            &receiver,
            Instant::now() + Duration::from_secs(60),
            0,
            |value| handled.push(value),
        );
        assert_eq!(handled.len(), CONTROL_UI_MAX_REQUESTS_PER_FRAME);
        assert_eq!(receiver.len(), 2);
        assert!(observation.queue_has_more);
        assert!(
            !observation.budget_exceeded,
            "stopping on the count ceiling is not a budget stop"
        );
    }

    #[test]
    fn a_capture_that_exhausts_the_budget_ends_the_frame_drain() {
        // The count ceiling is the deterministic guard; the elapsed-time
        // budget is the authoritative one (plan §10.2). Prove the latter on
        // its own: captures that each cost the whole budget must not run two
        // to a frame, although the count ceiling alone would allow four. A
        // scheduler that preempts the thread for longer than the budget
        // before the first check makes the drain run nothing, which proves
        // nothing either way — try again, a few times.
        let budget = Duration::from_micros(CONTROL_UI_BUDGET_US);
        let mut last = None;
        for _ in 0..5 {
            let (sender, receiver) = bounded(4);
            for value in 0..4 {
                sender.send(value).unwrap();
            }
            let mut handled = 0usize;
            let observation = drain_bounded_since(&receiver, Instant::now(), 0, |_| {
                handled += 1;
                let until = Instant::now() + budget;
                while Instant::now() < until {
                    std::hint::spin_loop();
                }
            });
            last = Some((handled, observation, receiver.len()));
            if handled == 1 {
                break;
            }
        }
        let (handled, observation, remaining) = last.expect("at least one attempt ran");
        assert_eq!(
            handled, 1,
            "the second capture must wait for the next frame"
        );
        assert_eq!(observation.processed, 1);
        assert!(observation.budget_exceeded);
        assert!(observation.queue_has_more);
        assert_eq!(remaining, 3);
    }

    #[test]
    fn exit_with_access_disabled_costs_nothing() {
        // The default state: no gateway thread exists, none will report, and
        // the application's exit must not wait for one.
        let mut access = ControlAccess::new();
        let started = Instant::now();
        access.shutdown_for_exit();
        assert!(
            started.elapsed() < Duration::from_millis(EXIT_SHUTDOWN_TIMEOUT_MS / 4),
            "a disabled gateway returned at once, not after the exit timeout"
        );
    }

    #[test]
    fn a_revoked_connection_stays_revoked_when_its_socket_closes() {
        // Revoking closes the socket, so the disconnect it causes lands on the
        // same frame as any request the revoked client had already queued.
        // `poll_statuses` runs before `drain_bounded_since`, so lifting the
        // revocation here would hand that request a clean bill of health and
        // let it act. Connection IDs are random per connection, so keeping the
        // id costs nothing: no later client can inherit it.
        let mut access = ControlAccess::new();
        let (_requests_tx, requests) = bounded(1);
        let (statuses_tx, statuses) = bounded(1);
        let (commands, _commands_rx) = bounded(1);
        let connection_id = ConnectionId::from_bytes([7; 16]);
        access.state = AccessState::Enabled(GatewayRuntime {
            grant_generation: 0,
            requests,
            statuses,
            commands,
            cancellation: Arc::new(AtomicBool::new(false)),
            public: GatewayPublicInfo {
                instance_id: InstanceId::from_bytes([1; 16]),
                port: 0,
                descriptor_path: PathBuf::new(),
                published_at_unix_ms: 0,
            },
        });
        access.revoked_connections.insert(connection_id.clone());
        statuses_tx
            .try_send(ConnectionStatus::Disconnected(connection_id.clone()))
            .unwrap();
        access.poll_statuses(Instant::now());
        assert!(
            access.revoked_connections.contains(&connection_id),
            "the revocation outlives the disconnect it caused"
        );
    }

    #[test]
    fn activity_updates_leave_capacity_for_connection_lifecycle_events() {
        let high_watermark = activity_status_high_watermark(CONTROL_MAX_CONNECTIONS);
        assert_eq!(
            GATEWAY_STATUS_CAPACITY - high_watermark,
            CONTROL_MAX_CONNECTIONS * GATEWAY_CRITICAL_STATUS_SLOTS_PER_CONNECTION
        );
    }
}

mod cockpit_tier_tests {
    use super::*;

    /// D17: the seam that starts a gateway under a named ceiling — how the
    /// trade-shaping dedup test reaches the `trader` ceiling no grant hands
    /// out — exists in the test build only. Its module is declared under
    /// `#[cfg(test)]`, and nowhere else, so a release binary cannot hand that
    /// ceiling out by calling it; `quantick_control_host::grant`'s tests prove
    /// no grant can either.
    #[test]
    fn the_named_ceiling_seam_is_compiled_for_tests_alone() {
        let source = include_str!("../../gateway.rs");
        let declarations: Vec<usize> = source
            .lines()
            .enumerate()
            .filter(|(_, line)| line.trim() == "mod retry_seams;")
            .map(|(index, _)| index)
            .collect();
        assert_eq!(declarations.len(), 1, "one declaration of the seam module");
        // The attributes stacked on the declaration: the seam file's `#[path]`
        // sits between, so the gate is any of them, not only the nearest.
        let lines: Vec<&str> = source.lines().collect();
        let mut attributes = lines[..declarations[0]]
            .iter()
            .rev()
            .take_while(|line| line.trim().starts_with("#["));
        assert!(
            attributes.any(|line| line.trim() == "#[cfg(test)]"),
            "the seam module ships only in the test build"
        );
        assert!(
            !source.contains("fn enable_for_test_under_ceiling"),
            "the named-ceiling entry point lives in the test-only seam, not in gateway.rs"
        );
    }
}
