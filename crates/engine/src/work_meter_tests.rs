use super::*;

#[test]
fn a_tally_sees_its_own_threads_work_and_no_other() {
    let before = tally();
    let boxed = std::hint::black_box(vec![0_u8; 4_096]);
    let mut grown: Vec<u64> = Vec::with_capacity(4);
    for value in 0..64 {
        grown.push(std::hint::black_box(value));
    }
    let mine = tally().since(before);
    assert!(mine.allocs >= 2, "{mine:?}");
    assert!(mine.alloc_bytes >= 4_096 + 32, "{mine:?}");
    assert!(mine.reallocs >= 1, "{mine:?}");
    assert!(mine.realloc_copy_bytes >= 32, "{mine:?}");
    drop((boxed, grown));

    let before = tally();
    std::thread::spawn(|| std::hint::black_box(vec![0_u8; 1 << 20]))
        .join()
        .expect("the helper thread finishes");
    let mine = tally().since(before);
    assert!(
        mine.alloc_bytes < 1 << 20,
        "another thread's megabyte is not this thread's work: {mine:?}"
    );
}
