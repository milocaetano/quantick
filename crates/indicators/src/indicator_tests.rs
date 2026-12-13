use super::*;

#[test]
fn ctx_cvd_reads_count_back_from_current() {
    let cvd = [1.0, -2.0, 3.5];
    let ctx = Ctx {
        bar_index: 2,
        cvd: &cvd,
    };
    assert_eq!(ctx.cvd_now(), 3.5);
    assert_eq!(ctx.cvd_back(0), 3.5);
    assert_eq!(ctx.cvd_back(2), 1.0);
    assert!(ctx.cvd_back(3).is_nan(), "before history => na");
}

#[test]
fn empty_cvd_reads_na() {
    let ctx = Ctx {
        bar_index: 0,
        cvd: &[],
    };
    assert!(ctx.cvd_now().is_nan());
}

#[test]
fn eval_error_displays_bar_and_message() {
    let err = EvalError {
        bar_index: 41,
        message: "division of incompatible kinds".into(),
    };
    let text = err.to_string();
    assert!(text.contains("bar 41"), "{text}");
    assert!(text.contains("incompatible kinds"), "{text}");
}
