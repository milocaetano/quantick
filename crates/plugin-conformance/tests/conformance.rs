//! `fake-exec-plugin` keeps every rule, and each scenario fails on a plugin
//! broken in the way it guards against, for that reason and no other.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::time::Duration;

use quantick_plugin_conformance::scenarios::ALL;
use quantick_plugin_conformance::{
    Broker, BrokerRequest, Failure, FakeBroker, FakeCore, Hold, Limits, Market, PluginCommand,
    Scenario,
};
use quantick_plugin_protocol::Decimal;
use serde_json::{Value, json};

mod scratch {
    quantick_test_support::scratch!();
}
use scratch::ScratchDir;

/// For a busy machine: a healthy plugin finishes on events, long before this.
const PATIENT: Duration = Duration::from_secs(20);

/// The limits of every run but one of each scenario. The scenario that sees the
/// 6 s pass is shorter; the wait for cancels is longer, so that a stall of the
/// machine is not taken for a broken rule.
const SHORT: Limits = Limits {
    cancel: Duration::from_secs(3),
    flatten: Duration::from_secs(4),
};

fn command(dir: &ScratchDir, config: &Value, deadline: Duration) -> PluginCommand {
    PluginCommand {
        program: PathBuf::from(env!("CARGO_BIN_EXE_fake-exec-plugin")),
        args: Vec::new(),
        plugin_id: "fake-exec-plugin".to_string(),
        config: Some(dir.write("plugin.json", &config.to_string())),
        dir: dir.path().to_path_buf(),
        deadline,
        quiet: Duration::from_millis(250),
        limits: Limits::default(),
    }
}

/// Run one scenario against the fake with `config`, on a broker of its own.
fn run(
    scenario: &Scenario,
    config: Value,
    limits: Limits,
    deadline: Duration,
) -> Result<(), Failure> {
    run_stalled(scenario, config, limits, deadline, 0)
}

/// The same, on a broker whose first `stalls` fills of a stop hold up this process.
fn run_stalled(
    scenario: &Scenario,
    mut config: Value,
    limits: Limits,
    deadline: Duration,
    stalls: usize,
) -> Result<(), Failure> {
    let dir = ScratchDir::new(scenario.name);
    let broker = FakeBroker::start()?;
    config["broker"] = json!(broker.port());
    let mut broker = Stalling { broker, stalls };
    config["cancel_ms"] = json!(limits.cancel.as_millis() as u64);
    config["flatten_ms"] = json!(limits.flatten.as_millis() as u64);
    let mut command = command(&dir, &config, deadline);
    command.limits = limits;
    let mut core = FakeCore::launch(&command)?;
    (scenario.run)(&mut core, &mut broker)
}

struct Stalling {
    broker: FakeBroker,
    stalls: usize,
}

impl Broker for Stalling {
    fn market(&self) -> Market {
        self.broker.market()
    }

    fn requests_received(&mut self) -> Vec<BrokerRequest> {
        self.broker.requests_received()
    }

    fn fill(&mut self, id: &str, quantity: Decimal, price: Decimal) {
        if self.stalls > 0 && id.ends_with("-stop") {
            self.stalls -= 1;
            std::thread::sleep(SHORT.cancel);
        }
        self.broker.fill(id, quantity, price);
    }

    fn hold(&mut self, what: Hold, held: bool) {
        self.broker.hold(what, held);
    }

    fn block_entries(&mut self) {
        self.broker.block_entries();
    }

    fn place_foreign(&mut self) {
        self.broker.place_foreign();
    }

    fn link(&mut self, up: bool) {
        self.broker.link(up);
    }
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
    let other = json!({"stops": "market", "linked_exits": false, "flatten_cancels": "all"});
    for (config, limits) in [
        (json!({}), Limits::default()),
        (json!({"one_at_a_time": true}), SHORT),
        (other, SHORT),
    ] {
        if let Err(failure) = run(scenario, config.clone(), limits, PATIENT) {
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
    second_set_waits_for_a_live_one,
    cancel_passes_waiting_entries,
    flatten_passes_waiting_entries,
    closes_are_never_queued,
    blocked_entries_keep_exits,
    end_of_file_sends_nothing,
    shutdown_sends_nothing,
    restart_keeps_ids,
    snapshot_lists_final_orders,
    foreign_order_is_left_alone,
    flatten_runs_once_per_request,
    flatten_is_per_symbol,
    flatten_closes_what_is_open_after_its_cancels,
    flatten_waits_two_seconds_for_its_cancels,
    flatten_cancels_a_resting_close,
    flatten_order_keeps_its_id,
    unanswered_close_is_unknown,
    lagging_position_is_said,
    amend_keeps_omitted_prices,
    linked_exits_match_the_declaration,
    lost_link_is_said,
    refused_line_is_answered,
}

/// Each line: the scenario, the fault, and words of the failure it must cause.
const BROKEN: &str = "
repeated_order_is_sent_once | repeat_is_sent | a repeated id reached the broker
unanswered_order_is_never_rejected | repeat_is_rejected | was reported Rejected
repeated_set_is_a_repeat_as_a_whole | part_repeat_is_new | was reported Rejected
repeated_set_is_a_repeat_as_a_whole | repeat_is_sent | 'one-stop' was reported Rejected
repeated_set_is_a_repeat_as_a_whole | new_id_is_unknown | 'new-target' must be rejected
second_set_waits_for_a_live_one | second_set_is_sent | 'two-stop' must be rejected
second_set_waits_for_a_live_one | unknown_set_blocks | to receive Place(Some(four-stop))
cancel_passes_waiting_entries | waits_for_answers | the broker to receive Cancel
flatten_passes_waiting_entries | waits_for_answers | the broker to receive a flatten
cancel_passes_waiting_entries | cancel_keeps_queue | a cancelled order reached the broker later
flatten_passes_waiting_entries | flatten_keeps_queue | a queued order reached the broker after the flatten
closes_are_never_queued | close_is_queued | to receive Place(Some(c))
closes_are_never_queued | close_waits_for_the_link | an exit refused without a link reached the broker
blocked_entries_keep_exits | blocked_stops_exits | was answered ok: false
blocked_entries_keep_exits | blocked_takes_entries | 'c' must be rejected
blocked_entries_keep_exits | blocked_is_checked_before_repeat | 'b' was reported Rejected
end_of_file_sends_nothing | leaves_by_cancelling | after the core left reached the broker
end_of_file_sends_nothing | stays_after_the_core | to exit after EndOfFile
shutdown_sends_nothing | leaves_by_cancelling | after the core left reached the broker
shutdown_sends_nothing | stays_after_the_core | to exit after Shutdown
restart_keeps_ids | restart_forgets_ids | the snapshot must list 'a'
restart_keeps_ids | restored_order_is_new | repeated after a restart reached the broker
restart_keeps_ids | new_id_is_rejected | 'new-target' must be unknown
snapshot_lists_final_orders | snapshot_omits_final_orders | the snapshot must list 'a'
foreign_order_is_left_alone | foreign_is_own | has no id
foreign_order_is_left_alone | flatten_cancels_foreign | the flatten reached a foreign order
foreign_order_is_left_alone | flatten_result_hides_orders | did not name the foreign order
flatten_runs_once_per_request | flatten_runs_again | a repeated flatten request reached the broker
flatten_runs_once_per_request | repeated_flatten_is_silent | the repeated flatten_result
flatten_is_per_symbol | flatten_ignores_the_symbol | was answered sent: false
flatten_closes_what_is_open_after_its_cancels | flatten_does_not_wait | closed before its cancels were answered
flatten_closes_what_is_open_after_its_cancels | flatten_is_late | closed before its cancels were answered
flatten_closes_what_is_open_after_its_cancels | flatten_trusts_the_shown_position | left a position of 1
flatten_waits_two_seconds_for_its_cancels | flatten_waits_for_every_cancel | the broker to receive a flatten
flatten_waits_two_seconds_for_its_cancels | replaced_flatten_restarts_the_wait | began its wait again
flatten_waits_two_seconds_for_its_cancels | flatten_is_never_replaced | after a later one replaced it
flatten_waits_two_seconds_for_its_cancels | replaced_flatten_still_closes | flattens, not 1
flatten_cancels_a_resting_close | flatten_leaves_its_old_close | to receive Cancel
flatten_order_keeps_its_id | flatten_order_is_unmarked | to be reported Filled
flatten_order_keeps_its_id | snapshot_omits_flatten_orders | the snapshot must list
unanswered_close_is_unknown | unanswered_close_is_silent | a flatten_result
lagging_position_is_said | position_lag_is_hidden | is not inferred
lagging_position_is_said | inferred_flat_is_sure | was answered sent: true
amend_keeps_omitted_prices | amend_drops_omitted_prices | the amend must leave
amend_keeps_omitted_prices | empty_amend_is_sent | was answered ok: true
linked_exits_match_the_declaration | pair_is_not_linked | 'one-stop' to be reported Cancelled
linked_exits_match_the_declaration | pair_is_taken_undeclared | 'one-stop' must be rejected
lost_link_is_said | offline_snapshot_is_complete | says complete: true
lost_link_is_said | drop_is_a_rejection | unknown, not Some(Rejected)
lost_link_is_said | drop_is_a_guess | unknown, not Some(Working)
refused_line_is_answered | refused_line_is_silent | the result of request
refused_line_is_answered | refused_line_ends_the_session | closed the connection
";

#[test]
fn each_scenario_fails_on_a_plugin_that_breaks_its_rule() {
    let rows: Vec<Vec<&str>> = BROKEN
        .lines()
        .filter(|line| !line.is_empty())
        .map(|line| line.split(" | ").collect())
        .collect();
    for scenario in ALL {
        let named = rows.iter().any(|row| row[0] == scenario.name);
        assert!(named, "{} has no broken plugin", scenario.name);
    }
    check(&rows, |row| {
        let [name, fault, expected] = row.as_slice() else {
            return Err(format!("not a row: {row:?}"));
        };
        let scenario = ALL.iter().find(|scenario| scenario.name == *name);
        let scenario = scenario.ok_or(format!("no scenario {name}"))?;
        let linked = *fault != "pair_is_taken_undeclared";
        let queues = fault.ends_with("_keeps_queue") || *fault == "close_is_queued";
        let config = json!({"fault": fault, "linked_exits": linked, "one_at_a_time": queues});
        match run(scenario, config, SHORT, PATIENT) {
            // An id is quoted in a failure and not in a row.
            Err(failure) if failure.to_string().replace('"', "").contains(expected) => Ok(()),
            verdict => Err(format!(
                "{name} ({}) on {fault}: expected '{expected}', got {verdict:?}",
                scenario.rule
            )),
        }
    });
}

#[test]
fn a_stall_of_the_test_itself_is_tried_again_and_never_a_pass() {
    let name = "flatten_closes_what_is_open_after_its_cancels";
    let scenario = ALL.iter().find(|scenario| scenario.name == name);
    let scenario = scenario.expect("a scenario of this name");
    let verdict = |stalls| run_stalled(scenario, json!({}), SHORT, PATIENT, stalls);
    let once = verdict(1);
    assert!(once.is_ok(), "{once:?}");
    let always = verdict(3);
    assert!(matches!(always, Err(Failure::TooSlow)), "{always:?}");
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
        let verdict = run(scenario, config.clone(), SHORT, deadline);
        match (verdict, hangs) {
            (Err(Failure::Timeout(_)), true) => Ok(()),
            (Err(Failure::Closed | Failure::Io(_)), false) => Ok(()),
            (verdict, _) => Err(format!("{} on {config}: got {verdict:?}", scenario.name)),
        }
    });
}

#[test]
fn a_hello_the_core_cannot_accept_starts_no_session() {
    let broker = FakeBroker::start().expect("a broker");
    for (mut config, plugin_id, expected) in [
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
            json!({"stop": "limit"}),
            "fake-exec-plugin",
            "exited before connecting",
        ),
    ] {
        config["broker"] = json!(broker.port());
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
