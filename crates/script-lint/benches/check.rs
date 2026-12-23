//! One check of a 300-line script has a 5 ms budget: `cargo bench -p
//! quantick-script-lint` measures it in release and fails over budget.

use std::time::{Duration, Instant};

const BUDGET: Duration = Duration::from_millis(5);

fn main() -> std::process::ExitCode {
    let mut source = String::from("indicator(\"Long\");\n");
    for line in 1..300 {
        source.push_str(&format!(
            "const v{line} = Math.max(ta.sma(close, 20), high[0]);\n"
        ));
    }
    // The first check reads the script model, once per process.
    assert!(quantick_script_lint::check(&source).is_empty());
    let mut runs: Vec<Duration> = (0..101)
        .map(|_| {
            let started = Instant::now();
            std::hint::black_box(quantick_script_lint::check(std::hint::black_box(&source)));
            started.elapsed()
        })
        .collect();
    runs.sort_unstable();
    let median = runs[runs.len() / 2];
    println!("check of a 300-line script: median {median:?}, budget {BUDGET:?}");
    if median < BUDGET {
        std::process::ExitCode::SUCCESS
    } else {
        std::process::ExitCode::FAILURE
    }
}
