use super::spawn_detached;

#[test]
fn a_detached_job_runs_on_a_thread_with_its_name() {
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    spawn_detached("quantick-threads-test", move || {
        let name = std::thread::current().name().map(str::to_owned);
        let _ = sender.send(name);
    })
    .expect("the OS starts the thread");
    let name = receiver.recv().expect("the job answers");
    assert_eq!(name.as_deref(), Some("quantick-threads-test"));
}
