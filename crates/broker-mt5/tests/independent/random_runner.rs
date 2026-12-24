//! Thousands of random sessions. Every property
//! prints its seeds past the test harness's capture: set
//! `QUANTICK_TEST_SEED` to the first of them to take the same cases again.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::Write as _;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed, TestError, TestRunner};

/// To the job's log even when the test passes.
pub fn log(line: &str) {
    let _ = writeln!(std::io::stderr().lock(), "{line}");
}

/// Take `batches` runs of `cases`, each on its own printed seed, and report
/// the smallest failure of every one of them.
pub fn try_all<S: Strategy>(
    name: &str,
    batches: u64,
    cases: u32,
    strategy: &S,
    run: impl Fn(&S::Value) -> Result<(), String>,
) {
    let given = std::env::var("QUANTICK_TEST_SEED").ok();
    let first: u64 = given.map_or_else(
        || {
            let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
            u64::from(now.subsec_nanos()) + now.as_secs() * 1_000_000_000
        },
        |seed| seed.parse().unwrap(),
    );
    let began = Instant::now();
    let mut failures = Vec::new();
    for seed in first..first + batches {
        let mut runner = TestRunner::new(Config {
            cases,
            failure_persistence: None,
            rng_seed: RngSeed::Fixed(seed),
            max_shrink_iters: 4_000,
            ..Config::default()
        });
        match runner.run(strategy, |value| run(&value).map_err(TestCaseError::fail)) {
            Ok(()) => {}
            Err(TestError::Fail(why, value)) => {
                failures.push(format!("seed {seed}: {value:?}\n  {why}"));
            }
            Err(abort) => failures.push(format!("seed {seed}: {abort}")),
        }
    }
    log(&format!(
        "RANDOM {name}: seeds {first} to {}, {cases} cases each, {} failed, {} s",
        first + batches - 1,
        failures.len(),
        began.elapsed().as_secs(),
    ));
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}
