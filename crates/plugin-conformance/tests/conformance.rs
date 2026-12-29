//! `fake-exec-plugin` keeps every rule, and each scenario fails on a plugin
//! broken in the way it guards against, for that reason and no other.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use quantick_plugin_conformance::scenarios::ALL;
use quantick_plugin_conformance::{
    AccountChange, Broker, BrokerRequest, Driver, Failure, FakeBroker, FakeCore, Hold, Limits,
    Market, PluginCommand, Scenario, Session,
};
use quantick_plugin_protocol::{
    Decimal, FLATTEN_ID_PREFIX, HostToPluginMsg, OrderSide, OrderStatus, PluginToHostMsg,
    ProtectPlace,
};
use serde_json::{Value, json};

mod scratch {
    quantick_test_support::scratch!();
}
use scratch::ScratchDir;

/// For a busy machine: a healthy plugin finishes on events, long before this.
const PATIENT: Duration = Duration::from_secs(20);

/// For a run that must end in a timeout. One kind of the healthy runs has it too, so
/// a machine too slow for it fails there instead of passing for the wrong reason.
const SILENCE: Duration = Duration::from_secs(5);

/// The limits of every run but one of each scenario: only the 6 s and the 12 s are shorter.
const SHORT: Limits = Limits {
    cancel: Duration::from_secs(2),
    flatten: Duration::from_secs(3),
    close: Duration::from_secs(6),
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

/// The same, on a broker whose first `stalls` fills of 1 hold up this process.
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
    config["close_ms"] = json!(limits.close.as_millis() as u64);
    let mut command = command(&dir, &config, deadline);
    command.limits = limits;
    let mut core = FakeCore::launch(&command, broker.market())?;
    scenario.check(&mut core, &mut broker)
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
        if self.stalls > 0 && quantity == Decimal::ONE {
            self.stalls -= 1;
            std::thread::sleep(SHORT.cancel);
        }
        self.broker.fill(id, quantity, price);
    }

    fn trigger(&mut self, id: &str) {
        self.broker.trigger(id);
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

    fn change_account(&mut self, what: AccountChange) {
        self.broker.change_account(what);
    }
}

/// Run every row on a few threads, since most of a run is waiting.
fn on_threads<T: Sync, R: Send>(rows: &[T], run: impl Fn(&T) -> R + Sync) -> Vec<R> {
    const WORKERS: usize = 12;
    let waiting = Mutex::new(rows.iter());
    let next = || waiting.lock().expect("no worker panicked").next();
    let work = || std::iter::from_fn(next).map(&run).collect::<Vec<_>>();
    std::thread::scope(|scope| {
        let workers: Vec<_> = (0..WORKERS).map(|_| scope.spawn(work)).collect();
        let done = workers.into_iter().map(|worker| worker.join());
        done.flat_map(|rows| rows.expect("a worker finishes"))
            .collect()
    })
}

/// Report every row that fails.
fn check<T: Sync>(rows: &[T], verdict: impl Fn(&T) -> Result<(), String> + Sync) {
    let verdicts = on_threads(rows, verdict);
    let failed: Vec<_> = verdicts.into_iter().filter_map(Result::err).collect();
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// Every scenario against the healthy fake, as each kind of plugin it can declare,
/// and the failures by scenario.
static HEALTHY: LazyLock<Vec<(&str, String)>> = LazyLock::new(|| {
    let other = json!({"stops": "market", "linked_exits": false, "flatten_cancels": "all"});
    let kinds = [
        (json!({}), Limits::default(), PATIENT),
        (json!({"one_at_a_time": true}), SHORT, SILENCE),
        (other, SHORT, PATIENT),
    ];
    let runs: Vec<_> = kinds
        .iter()
        .flat_map(|kind| ALL.iter().map(move |scenario| (scenario, kind)))
        .collect();
    let failures = on_threads(&runs, |(scenario, (config, limits, deadline))| {
        let verdict = run(scenario, config.clone(), *limits, *deadline);
        let failure = verdict.err()?;
        Some((scenario.name, format!("with {config}: {failure}")))
    });
    failures.into_iter().flatten().collect()
});

/// A test per scenario, so a run says by name which rules the fake keeps.
macro_rules! healthy {
    ($($name:ident,)*) => {
        mod healthy {
            $(#[test]
            fn $name() {
                let mine = super::HEALTHY.iter().filter(|(name, _)| *name == stringify!($name));
                let failures: Vec<_> = mine.collect();
                assert!(failures.is_empty(), "{failures:?}");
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
    flatten_leaves_the_orders_of_another_symbol,
    flatten_buys_back_a_short,
    flatten_closes_what_is_open_after_its_cancels,
    flatten_counts_the_fills_of_a_stop,
    flatten_names_a_stop_still_live,
    flatten_waits_two_seconds_for_its_cancels,
    flatten_cancels_a_resting_close,
    flatten_order_keeps_its_id,
    unanswered_close_is_unknown,
    lagging_position_is_said,
    flatten_leaves_the_part_an_earlier_close_covers,
    flatten_closes_what_an_old_close_left,
    unknown_position_is_said,
    lost_link_ends_a_position,
    account_change_refuses_requests,
    account_change_stops_a_flatten,
    amend_keeps_omitted_prices,
    linked_exits_match_the_declaration,
    amend_moves_a_protective_stop,
    part_of_a_pair_keeps_the_other_order,
    triggered_stop_is_said,
    lost_link_is_said,
    refused_line_is_answered,
}

/// Each line: the scenario, the fault, and words of the failure it must cause. The
/// slowest runs come first.
const BROKEN: &str = "
flatten_waits_two_seconds_for_its_cancels | replaced_flatten_restarts_the_wait | began its wait again
flatten_waits_two_seconds_for_its_cancels | flatten_is_never_replaced | after a later one replaced it
flatten_waits_two_seconds_for_its_cancels | replaced_flatten_still_closes | after a later one replaced it
repeated_order_is_sent_once | repeat_is_sent | a repeated id reached the broker
unanswered_order_is_never_rejected | repeat_is_rejected | was reported Rejected
repeated_set_is_a_repeat_as_a_whole | part_repeat_is_new | was reported Rejected
repeated_set_is_a_repeat_as_a_whole | repeat_is_sent | 'one-stop' was reported Rejected
repeated_set_is_a_repeat_as_a_whole | new_id_is_unknown | 'new-target' must be rejected
second_set_waits_for_a_live_one | second_set_is_sent | 'two-stop' must be rejected
second_set_waits_for_a_live_one | link_resends_unanswered | 'three-stop' reached the broker more than once
cancel_passes_waiting_entries | cancel_keeps_queue | a cancelled order reached the broker later
flatten_passes_waiting_entries | flatten_keeps_queue | a queued order reached the broker after the flatten
closes_are_never_queued | close_waits_for_the_link | an exit refused without a link reached the broker
blocked_entries_keep_exits | blocked_stops_exits | was answered ok: false
blocked_entries_keep_exits | blocked_takes_entries | 'c' must be rejected
blocked_entries_keep_exits | blocked_is_checked_before_repeat | 'b' was reported Rejected
shutdown_sends_nothing | leaves_by_cancelling | after the core left reached the broker
restart_keeps_ids | restart_forgets_ids | the snapshot must list 'e1'
restart_keeps_ids | leaves_by_cancelling | the snapshot must list 'b' as PartiallyFilled
restart_keeps_ids | restored_order_is_new | repeated after a restart reached the broker
restart_keeps_ids | new_id_is_rejected | 'new-target' must be unknown
snapshot_lists_final_orders | snapshot_omits_final_orders | the snapshot must list 'e1'
snapshot_lists_final_orders | snapshot_mixes_symbols | has the position of
snapshot_lists_final_orders | position_lag_is_hidden | is not inferred
foreign_order_is_left_alone | foreign_is_own | has no id
foreign_order_is_left_alone | flatten_cancels_foreign | the flatten reached a foreign order
foreign_order_is_left_alone | flatten_result_hides_orders | did not name the foreign order
flatten_runs_once_per_request | flatten_runs_again | a repeated flatten request reached the broker
flatten_is_per_symbol | flatten_ignores_the_symbol | was answered sent: false
flatten_leaves_the_orders_of_another_symbol | flatten_cancels_every_symbol | the flatten cancelled
flatten_leaves_the_orders_of_another_symbol | flatten_drops_every_queue | the flatten dropped
flatten_buys_back_a_short | flatten_always_sells | left a position of -4
flatten_closes_what_is_open_after_its_cancels | flatten_does_not_wait | closed before its cancels were answered
flatten_closes_what_is_open_after_its_cancels | flatten_is_late | closed before its cancels were answered
flatten_closes_what_is_open_after_its_cancels | flatten_trusts_the_shown_position | left a position of 1
flatten_counts_the_fills_of_a_stop | flatten_does_not_wait | closed before its cancels were answered
flatten_names_a_stop_still_live | flatten_result_hides_orders | did not name the stop
flatten_order_keeps_its_id | snapshot_omits_flatten_orders | the snapshot must list
flatten_leaves_the_part_an_earlier_close_covers | flatten_counts_no_earlier_close | left a position of -1
flatten_leaves_the_part_an_earlier_close_covers | listed_close_is_called_unknown | must be listed as Working
flatten_leaves_the_part_an_earlier_close_covers | ended_close_is_sent_again | a close nobody asked for reached the broker
lagging_position_is_said | lag_is_unknown | only lacks a reported fill has no net
lagging_position_is_said | position_lag_is_hidden | is not inferred
lagging_position_is_said | inferred_flat_is_sure | was answered sent: true
unknown_position_is_said | unknown_is_flat | an unknown position has no net
unknown_position_is_said | unknown_is_closed | was answered sent: true
unknown_position_is_said | unknown_is_closed_unsaid | closed a position the plugin does not know
unknown_position_is_said | unknown_is_not_explained | did not say why it closed nothing
lost_link_ends_a_position | lost_link_keeps_the_position | the position is 3 or unknown, not Some(2)
account_change_refuses_requests | account_is_ignored | must be unknown before the new account
account_change_refuses_requests | only_the_login_is_compared | for an earlier account reached the broker
account_change_refuses_requests | the_trade_mode_is_not_compared | for an earlier account reached the broker
account_change_refuses_requests | account_change_keeps_queue | for an earlier account reached the broker
account_change_refuses_requests | account_refusal_has_no_reason | must be rejected for its account
account_change_refuses_requests | open_orders_stay_as_they_were | must be unknown before the new account
account_change_stops_a_flatten | stopped_flatten_still_closes | what a stopped flatten still sent
account_change_stops_a_flatten | account_is_ignored | did not stop for its account
account_change_stops_a_flatten | trade_mode_is_ignored | did not stop for its account
account_change_stops_a_flatten | stopped_flatten_hides_its_cancels | must name one order cancelled
amend_keeps_omitted_prices | amend_drops_omitted_prices | the amend must leave
amend_keeps_omitted_prices | empty_amend_is_sent | was answered ok: true
linked_exits_match_the_declaration | pair_is_taken_undeclared | 'one-stop' must be rejected
amend_moves_a_protective_stop | protective_stop_is_fixed | was answered ok: false
part_of_a_pair_keeps_the_other_order | part_ends_the_pair | must stay for the rest
lost_link_is_said | offline_snapshot_is_complete | says complete: true
lost_link_is_said | link_resends_unanswered | 'a' reached the broker more than once
lost_link_is_said | offline_position_is_sure | is not inferred
lost_link_is_said | lost_link_keeps_the_position | a net without a link
lost_link_is_said | drop_is_a_rejection | unknown, not Some(Rejected)
refused_line_is_answered | refused_line_ends_the_session | closed the connection
";

/// The same, for a plugin that leaves the scenario waiting for this.
const SILENT: &str = "
flatten_waits_two_seconds_for_its_cancels | flatten_waits_for_every_cancel | the broker to receive a flatten
flatten_closes_what_an_old_close_left | old_close_is_left_out_for_good | the broker to receive a flatten
flatten_names_a_stop_still_live | flatten_waits_for_every_cancel | a flatten_result
second_set_waits_for_a_live_one | unknown_set_blocks | to receive Place(Some(four-stop))
cancel_passes_waiting_entries | waits_for_answers | the broker to receive Cancel
flatten_passes_waiting_entries | waits_for_answers | the broker to receive a flatten
closes_are_never_queued | close_is_queued | to receive Place(Some(c))
end_of_file_sends_nothing | stays_after_the_core | to exit after EndOfFile
flatten_runs_once_per_request | repeated_flatten_is_silent | the repeated flatten_result
flatten_cancels_a_resting_close | flatten_leaves_its_old_close | to receive Cancel
flatten_buys_back_a_short | net_has_no_sign | a position of -2
flatten_order_keeps_its_id | flatten_order_is_unmarked | order 'flatten-
unanswered_close_is_unknown | unanswered_close_is_silent | a flatten_result
linked_exits_match_the_declaration | pair_is_not_linked | 'one-stop' to be reported Cancelled
triggered_stop_is_said | trigger_is_not_said | the stop to be reported triggered
refused_line_is_answered | refused_line_is_silent | the result of request
";

#[test]
fn each_scenario_fails_on_a_plugin_that_breaks_its_rule() {
    let table = |table: &'static str| table.lines().filter(|line| !line.is_empty());
    let silent = table(SILENT).map(|line| (line, true));
    let rows: Vec<(Vec<&str>, bool)> = silent
        .chain(table(BROKEN).map(|line| (line, false)))
        .map(|(line, silent)| (line.split(" | ").collect(), silent))
        .collect();
    for scenario in ALL {
        let named = rows.iter().any(|(row, _)| row[0] == scenario.name);
        assert!(named, "{} has no broken plugin", scenario.name);
    }
    check(&rows, |(row, silent)| {
        let [name, fault, expected] = row.as_slice() else {
            return Err(format!("not a row: {row:?}"));
        };
        let scenario = ALL.iter().find(|scenario| scenario.name == *name);
        let scenario = scenario.ok_or(format!("no scenario {name}"))?;
        let linked = *fault != "pair_is_taken_undeclared";
        let queues = fault.ends_with("_queue") || *fault == "close_is_queued";
        let config = json!({"fault": fault, "linked_exits": linked, "one_at_a_time": queues});
        let deadline = if *silent { SILENCE } else { PATIENT };
        let verdict = run(scenario, config, SHORT, deadline);
        let timed_out = matches!(verdict, Err(Failure::Timeout(_)));
        match verdict {
            // An id is quoted in a failure and not in a row.
            Err(failure)
                if failure.to_string().replace('"', "").contains(expected)
                    && timed_out == *silent =>
            {
                Ok(())
            }
            verdict => Err(format!(
                "{name} ({}) on {fault}: expected '{expected}', got {verdict:?}",
                scenario.rule
            )),
        }
    });
}

/// The broker here states a position when it is watched or when an order fills, and
/// nothing does either.
#[test]
fn a_flatten_without_a_known_position_closes_nothing_and_says_so() {
    for (with_stop, expected) in [
        (false, "The position is not known, so nothing was closed."),
        (
            true,
            "The position is not known, so nothing was closed. A stop was cancelled too.",
        ),
    ] {
        let dir = ScratchDir::new("unknown-position");
        let mut broker = FakeBroker::start().expect("a broker");
        let market = broker.market();
        let command = command(&dir, &json!({"broker": broker.port()}), PATIENT);
        let mut core = FakeCore::launch(&command, market.clone()).expect("a session");
        wait_for(&mut core, |message| {
            matches!(message, PluginToHostMsg::ExecAccount { .. }).then_some(())
        });
        core.pump(0).expect("the core reads its account");
        if with_stop {
            let stop = HostToPluginMsg::ProtectPlace(ProtectPlace {
                account: core.account().clone(),
                stop_id: Some("stop".to_string()),
                target_id: None,
                symbol: market.symbol.clone(),
                side: OrderSide::Sell,
                quantity: Decimal::ONE,
                stop_price: Some(market.price(-40)),
                stop_limit: Some(market.price(-50)),
                target_price: None,
            });
            core.session_mut().send(&stop).expect("the stop is sent");
            let working = |message: &PluginToHostMsg| match message {
                PluginToHostMsg::OrderReport(report) => {
                    (report.status == OrderStatus::Working).then_some(())
                }
                _ => None,
            };
            wait_for(&mut core, working);
        }
        core.flatten().expect("the flatten is sent");
        let (sent, text) = wait_for(&mut core, |message| match message {
            PluginToHostMsg::FlattenResult { sent, text, .. } => Some((*sent, text.clone())),
            _ => None,
        });
        assert_eq!((sent, text.as_deref()), (false, Some(expected)));
        let received = broker.requests_received();
        let closed = received.iter().any(|request| match request {
            BrokerRequest::Place(Some(id)) => id.starts_with(FLATTEN_ID_PREFIX),
            _ => false,
        });
        assert!(!closed, "with a stop: {with_stop}: {received:?}");
    }
}

/// The first message of the session that `pick` accepts.
fn wait_for<T>(core: &mut FakeCore, pick: impl Fn(&PluginToHostMsg) -> Option<T>) -> T {
    let deadline = Instant::now() + PATIENT;
    loop {
        if let Some(found) = core.session().messages().iter().find_map(&pick) {
            return found;
        }
        assert!(Instant::now() < deadline, "the message never came");
        let wait = Duration::from_millis(10);
        core.session_mut().pump(wait).expect("the plugin runs");
    }
}

#[test]
fn a_stall_of_the_test_itself_is_tried_again_and_never_a_pass() {
    let name = "flatten_closes_what_is_open_after_its_cancels";
    let scenario = ALL.iter().find(|scenario| scenario.name == name);
    let scenario = scenario.expect("a scenario of this name");
    let verdicts = on_threads(&[1, 3], |stalls| {
        (
            *stalls,
            run_stalled(scenario, json!({}), SHORT, PATIENT, *stalls),
        )
    });
    for (stalls, verdict) in verdicts {
        let right = match stalls {
            1 => verdict.is_ok(),
            _ => matches!(verdict, Err(Failure::TooSlow)),
        };
        assert!(right, "{stalls} stalls: {verdict:?}");
    }
}

#[test]
fn a_plugin_that_hangs_or_crashes_fails_every_scenario() {
    // The first two messages only open the session.
    let (hang, crash) = (json!({"hang_after": 3}), json!({"crash_after": 3}));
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
        let failure = Session::launch(&command).expect_err("the session is refused");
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
