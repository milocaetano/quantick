use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use super::{current_thread_cpu_time, thread_cpu_time};

#[test]
fn a_spinning_thread_runs_up_cpu_time_a_sleeping_one_does_not() {
    let stop = Arc::new(AtomicBool::new(false));
    let spin_stop = Arc::clone(&stop);
    let spinning = thread::spawn(move || {
        while !spin_stop.load(Ordering::Relaxed) {
            std::hint::spin_loop();
        }
    });
    let sleep_stop = Arc::clone(&stop);
    let sleeping = thread::spawn(move || {
        while !sleep_stop.load(Ordering::Relaxed) {
            thread::sleep(Duration::from_millis(5));
        }
    });
    let goal = Duration::from_millis(50);
    let waited = Instant::now();
    let spun = loop {
        let spun = thread_cpu_time(&spinning).expect("the OS reads thread CPU time");
        if spun >= goal || waited.elapsed() > Duration::from_secs(10) {
            break spun;
        }
        thread::sleep(Duration::from_millis(5));
    };
    let slept = thread_cpu_time(&sleeping).expect("the OS reads thread CPU time");
    stop.store(true, Ordering::Relaxed);
    spinning.join().expect("the spinning thread ends");
    sleeping.join().expect("the sleeping thread ends");
    assert!(spun >= goal, "the spinning thread ran {spun:?}");
    assert!(slept < goal, "the sleeping thread ran {slept:?}");
}

#[test]
fn a_thread_reads_its_own_cpu_time() {
    let start = current_thread_cpu_time().expect("the OS reads thread CPU time");
    let waited = Instant::now();
    let goal = Duration::from_millis(20);
    while waited.elapsed() < Duration::from_secs(10) {
        if current_thread_cpu_time().is_some_and(|now| now - start >= goal) {
            return;
        }
        std::hint::spin_loop();
    }
    panic!("a spinning thread never ran {goal:?}");
}
