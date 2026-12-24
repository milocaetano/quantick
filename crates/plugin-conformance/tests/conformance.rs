//! `fake-exec-plugin` keeps every rule, and each scenario fails on a plugin
//! broken in the way it guards against, for that reason and no other.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::time::Duration;

use quantick_plugin_conformance::scenarios::ALL;
use quantick_plugin_conformance::{
    BrokerSetup, Failure, FakeBroker, FakeCore, PluginCommand, Scenario,
};
use quantick_plugin_protocol::{
    Decimal, FlattenCancels, HostToPluginMsg, OrderKind, OrderPlace, OrderRole, OrderSide,
    OrderStatus,
};
use serde_json::{Value, json};

mod scratch {
    quantick_test_support::scratch!();
}
use scratch::ScratchDir;

/// For a busy machine: a healthy plugin finishes on events, long before this.
const PATIENT: Duration = Duration::from_secs(20);

fn command(dir: &ScratchDir, config: &Value, deadline: Duration) -> PluginCommand {
    PluginCommand {
        program: PathBuf::from(env!("CARGO_BIN_EXE_fake-exec-plugin")),
        args: Vec::new(),
        plugin_id: "fake-exec-plugin".to_string(),
        config: Some(dir.write("plugin.json", &config.to_string())),
        dir: dir.path().to_path_buf(),
        deadline,
        quiet: Duration::from_millis(250),
    }
}

/// Run one scenario against the fake with `config`, on a broker of its own.
fn run(
    scenario: &Scenario,
    mut config: Value,
    flatten_cancels: FlattenCancels,
    deadline: Duration,
) -> Result<(), Failure> {
    let dir = ScratchDir::new(scenario.name);
    let mut broker = FakeBroker::start(BrokerSetup {
        flatten_cancels,
        ..BrokerSetup::default()
    })?;
    config["broker"] = json!(broker.port());
    let mut core = FakeCore::launch(&command(&dir, &config, deadline))?;
    (scenario.run)(&mut core, &mut broker)
}

/// Check every row on a few threads, since a failing plugin may spend its whole
/// deadline, and report every row that fails.
fn check<T: Sync>(rows: &[T], verdict: impl Fn(&T) -> Result<(), String> + Sync) {
    const WORKERS: usize = 6;
    let verdict = &verdict;
    let failed: Vec<String> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..WORKERS)
            .map(|first| {
                scope.spawn(move || {
                    let mine = rows.iter().skip(first).step_by(WORKERS);
                    mine.filter_map(|row| verdict(row).err())
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|worker| worker.join().expect("a worker finishes"))
            .collect()
    });
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// One scenario against the healthy fake, as each kind of plugin it can declare.
fn passes(name: &str) {
    let scenario = ALL.iter().find(|scenario| scenario.name == name);
    let scenario = scenario.expect("a scenario of this name");
    let (own, all) = (FlattenCancels::Own, FlattenCancels::All);
    let other = json!({"stops": "market", "linked_exits": false, "flatten_cancels": "all"});
    for (config, flatten_cancels) in [
        (json!({}), own),
        (json!({"one_at_a_time": true}), own),
        (other, all),
    ] {
        if let Err(failure) = run(scenario, config.clone(), flatten_cancels, PATIENT) {
            panic!("{name} with {config}: {failure}");
        }
    }
}

/// A test per scenario, so a run says by name which rules the fake keeps.
macro_rules! healthy {
    ($($name:ident,)*) => {
        mod healthy {
            $(#[test]
            fn $name() {
                super::passes(stringify!($name));
            })*
        }

        #[test]
        fn every_scenario_has_a_healthy_test() {
            let named = [$(stringify!($name)),*];
            let all: Vec<_> = ALL.iter().map(|scenario| scenario.name).collect();
            assert_eq!(named.as_slice(), all);
        }
    };
}

healthy! {
    repeated_order_is_sent_once,
    unanswered_order_is_never_rejected,
    repeated_set_is_a_repeat_as_a_whole,
    second_set_waits_for_the_first,
    cancel_passes_waiting_entries,
    flatten_passes_waiting_entries,
    cancel_drops_a_queued_order,
    flatten_drops_queued_orders,
    blocked_entries_keep_exits,
    end_of_file_sends_nothing,
    shutdown_sends_nothing,
    restart_keeps_ids,
    request_numbers_start_again,
    snapshot_lists_final_orders,
    foreign_order_is_left_alone,
    flatten_runs_once_per_request,
    flatten_order_is_marked,
    amend_keeps_omitted_prices,
    linked_exits_match_the_declaration,
    lost_link_is_said,
}

/// Each row: the scenario, the fault, and words of the failure it must cause.
const BROKEN: &[(&str, &str, &str)] = &[
    (
        "repeated_order_is_sent_once",
        "repeat_is_sent",
        "a repeated id reached the broker",
    ),
    (
        "repeated_order_is_sent_once",
        "repeat_is_rejected",
        "was reported Rejected",
    ),
    (
        "unanswered_order_is_never_rejected",
        "repeat_is_rejected",
        "was reported Rejected",
    ),
    (
        "repeated_set_is_a_repeat_as_a_whole",
        "part_repeat_is_new",
        "was reported Rejected",
    ),
    (
        "second_set_waits_for_the_first",
        "second_set_is_sent",
        "a new report on 'two-stop'",
    ),
    (
        "second_set_waits_for_the_first",
        "second_set_passes_unanswered",
        "a new report on 'two-stop'",
    ),
    (
        "cancel_passes_waiting_entries",
        "waits_for_answers",
        "the broker to receive Cancel",
    ),
    (
        "flatten_passes_waiting_entries",
        "waits_for_answers",
        "the broker to receive a flatten",
    ),
    (
        "blocked_entries_keep_exits",
        "blocked_stops_exits",
        "was answered ok: false",
    ),
    (
        "blocked_entries_keep_exits",
        "blocked_takes_entries",
        "'c' must be rejected",
    ),
    (
        "blocked_entries_keep_exits",
        "blocked_is_checked_before_repeat",
        "'b' was reported Rejected",
    ),
    (
        "end_of_file_sends_nothing",
        "leaves_by_cancelling",
        "after the core left reached the broker",
    ),
    (
        "end_of_file_sends_nothing",
        "stays_after_the_core",
        "to exit after EndOfFile",
    ),
    (
        "shutdown_sends_nothing",
        "leaves_by_cancelling",
        "after the core left reached the broker",
    ),
    (
        "shutdown_sends_nothing",
        "stays_after_the_core",
        "to exit after Shutdown",
    ),
    (
        "restart_keeps_ids",
        "restart_forgets_ids",
        "the snapshot must list 'a'",
    ),
    (
        "restart_keeps_ids",
        "restored_order_is_new",
        "repeated after a restart reached the broker",
    ),
    (
        "request_numbers_start_again",
        "requests_outlive_the_session",
        "the result of request 1",
    ),
    (
        "snapshot_lists_final_orders",
        "snapshot_omits_final_orders",
        "the snapshot must list 'a'",
    ),
    (
        "foreign_order_is_left_alone",
        "foreign_is_own",
        "own: true without an id",
    ),
    (
        "foreign_order_is_left_alone",
        "broker_flattens_all",
        "the flatten reached a foreign order",
    ),
    (
        "flatten_runs_once_per_request",
        "flatten_runs_again",
        "a repeated flatten request reached",
    ),
    (
        "flatten_order_is_marked",
        "flatten_order_is_unmarked",
        "own: false and role close",
    ),
    (
        "amend_keeps_omitted_prices",
        "amend_drops_omitted_prices",
        "the amend must leave",
    ),
    (
        "amend_keeps_omitted_prices",
        "empty_amend_is_sent",
        "was answered ok: true",
    ),
    (
        "linked_exits_match_the_declaration",
        "pair_is_not_linked",
        "'one-stop' to be reported Cancelled",
    ),
    (
        "linked_exits_match_the_declaration",
        "pair_is_taken_undeclared",
        "'one-stop' must be rejected",
    ),
    (
        "lost_link_is_said",
        "offline_snapshot_is_complete",
        "says complete: true",
    ),
    (
        "lost_link_is_said",
        "drop_is_a_rejection",
        "unknown, not Some(Rejected)",
    ),
    (
        "repeated_set_is_a_repeat_as_a_whole",
        "repeat_is_sent",
        "'one-stop' was reported Rejected",
    ),
    (
        "repeated_set_is_a_repeat_as_a_whole",
        "new_id_is_unknown",
        "'new-target' must be rejected",
    ),
    (
        "restart_keeps_ids",
        "new_id_is_rejected",
        "'new-target' must be unknown",
    ),
    (
        "cancel_drops_a_queued_order",
        "cancel_keeps_queue",
        "a cancelled order reached the broker later",
    ),
    (
        "flatten_drops_queued_orders",
        "flatten_keeps_queue",
        "a queued order reached the broker after the flatten",
    ),
    (
        "flatten_runs_once_per_request",
        "repeated_flatten_is_silent",
        "the result of request 1",
    ),
    (
        "lost_link_is_said",
        "drop_is_a_guess",
        "unknown, not Some(Working)",
    ),
];

#[test]
fn each_scenario_fails_on_a_plugin_that_breaks_its_rule() {
    for scenario in ALL {
        let named = BROKEN.iter().any(|(name, ..)| *name == scenario.name);
        assert!(named, "{} has no broken plugin", scenario.name);
    }
    check(BROKEN, |(name, fault, expected)| {
        let scenario = ALL.iter().find(|scenario| scenario.name == *name);
        let scenario = scenario.ok_or(format!("no scenario {name}"))?;
        // This one plugin declares "own" while its venue cancels everything.
        let flatten_cancels = match *fault {
            "broker_flattens_all" => FlattenCancels::All,
            _ => FlattenCancels::Own,
        };
        let linked = *fault != "pair_is_taken_undeclared";
        let queues = fault.ends_with("_keeps_queue");
        let config = json!({"fault": fault, "linked_exits": linked, "one_at_a_time": queues});
        match run(scenario, config, flatten_cancels, PATIENT) {
            Err(failure) if failure.to_string().contains(expected) => Ok(()),
            verdict => Err(format!(
                "{name} ({}) on {fault}: expected '{expected}', got {verdict:?}",
                scenario.rule
            )),
        }
    });
}

#[test]
fn a_plugin_that_hangs_or_crashes_fails_every_scenario() {
    let (hang, crash) = (json!({"hang_after": 1}), json!({"crash_after": 1}));
    let rows: Vec<_> = ALL
        .iter()
        .flat_map(|scenario| [(scenario, hang.clone()), (scenario, crash.clone())])
        .collect();
    check(&rows, |(scenario, config)| {
        // A hang must end in the timeout, however short; a crash must be seen first.
        let hangs = config.get("hang_after").is_some();
        let deadline = if hangs {
            Duration::from_secs(1)
        } else {
            PATIENT
        };
        let verdict = run(scenario, config.clone(), FlattenCancels::Own, deadline);
        match (verdict, hangs) {
            (Err(Failure::Timeout(_)), true) => Ok(()),
            (Err(Failure::Closed | Failure::Io(_)), false) => Ok(()),
            (verdict, _) => Err(format!("{} on {config}: got {verdict:?}", scenario.name)),
        }
    });
}

#[test]
fn a_hello_the_core_cannot_accept_starts_no_session() {
    for (config, plugin_id, expected) in [
        (
            json!({"execution_version": 2}),
            "fake-exec-plugin",
            "execution version 2",
        ),
        (
            json!({}),
            "another-plugin",
            "the hello is from 'fake-exec-plugin'",
        ),
        (
            json!({"anser": "fill"}),
            "fake-exec-plugin",
            "exited before connecting",
        ),
    ] {
        let dir = ScratchDir::new("hello");
        let mut command = command(&dir, &config, PATIENT);
        command.plugin_id = plugin_id.to_string();
        let failure = FakeCore::launch(&command).expect_err("the session is refused");
        assert!(
            failure.to_string().contains(expected),
            "{config}: {failure}"
        );
        let left = std::fs::read_dir(dir.path())
            .expect("the directory")
            .count();
        assert_eq!(left, 1, "{config}: the secret file is removed");
    }
}

/// Without a `broker` the plugin brings its own, set up by its configuration.
#[test]
fn the_plugin_alone_answers_as_configured() {
    for (config, expected) in [
        (json!({"answer": "fill"}), OrderStatus::Filled),
        (json!({"answer": "hold"}), OrderStatus::Working),
        (json!({"answer": "reject"}), OrderStatus::Rejected),
        (
            json!({"answer": "fill", "entries": "blocked"}),
            OrderStatus::Rejected,
        ),
    ] {
        let dir = ScratchDir::new("alone");
        let mut core = FakeCore::launch(&command(&dir, &config, PATIENT)).expect("a session");
        let entry = HostToPluginMsg::OrderPlace(OrderPlace {
            id: "a".to_string(),
            symbol: "WINZ26".to_string(),
            side: OrderSide::Buy,
            kind: OrderKind::Market,
            role: OrderRole::Entry,
            quantity: Decimal::ONE,
            price: None,
            stop_price: None,
            stop_limit: None,
        });
        core.send(&entry).expect("sent");
        if let Err(failure) = core.order("a", expected) {
            panic!("{config}: {failure}");
        }
    }
}
