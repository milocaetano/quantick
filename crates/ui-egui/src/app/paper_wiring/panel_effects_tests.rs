use std::cell::RefCell;

thread_local! {
    static STEPS: RefCell<Option<Vec<&'static str>>> = const { RefCell::new(None) };
}

pub(in crate::app) fn record(step: &'static str) {
    STEPS.with_borrow_mut(|steps| {
        if let Some(steps) = steps {
            steps.push(step);
        }
    });
}

pub(crate) fn observe<R>(run: impl FnOnce() -> R) -> (R, Vec<&'static str>) {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            STEPS.with_borrow_mut(|steps| *steps = None);
        }
    }
    STEPS.with_borrow_mut(|steps| {
        assert!(steps.is_none(), "paper recipient observation is not nested");
        *steps = Some(Vec::new());
    });
    let _reset = Reset;
    let result = run();
    let steps = STEPS.with_borrow_mut(|steps| steps.take().unwrap());
    (result, steps)
}
