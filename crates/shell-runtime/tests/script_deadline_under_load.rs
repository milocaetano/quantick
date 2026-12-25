//! A script call on a loaded machine. Alone in its binary on purpose: its
//! busy threads would slow every test beside it.

use std::num::NonZero;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use quantick_indicators::javascript::LIMITS;
use quantick_shell_runtime::scripts::script_runtime;
use serde_json::Value;

/// Busy threads take the script's core, not its deadline: a call that waits
/// for a core is no runaway.
#[test]
fn a_call_on_a_loaded_machine_is_not_out_of_time() {
    let stop = Arc::new(AtomicBool::new(false));
    let cores = thread::available_parallelism().map_or(4, NonZero::get);
    let busy: Vec<_> = (0..cores)
        .map(|_| {
            let stop = Arc::clone(&stop);
            thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    std::hint::spin_loop();
                }
            })
        })
        .collect();
    let source = "function work() { let n = 0; for (let i = 0; i < 2000; i++) n += i; return n; }";
    let answers: Vec<_> = (0..10)
        .map(|_| {
            let mut script = script_runtime().load(source, LIMITS)?;
            script.call("work", &Value::Null, LIMITS.fuel)
        })
        .collect();
    stop.store(true, Ordering::Relaxed);
    for thread in busy {
        thread.join().expect("the busy thread ends");
    }
    assert!(answers.iter().all(Result::is_ok), "{answers:?}");
}
