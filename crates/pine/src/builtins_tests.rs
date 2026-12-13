use super::*;

#[test]
fn every_listed_name_resolves_and_back() {
    for name in Builtin::all_names() {
        assert!(
            Builtin::lookup(name).is_some(),
            "`{name}` is listed but does not resolve"
        );
    }
}

#[test]
fn stateful_calls_are_exactly_the_kernel_family() {
    assert!(Builtin::TaEma.is_stateful_call());
    assert!(Builtin::TaValueWhen.is_stateful_call());
    assert!(Builtin::MathSum.is_stateful_call());
    assert!(!Builtin::MathAbs.is_stateful_call());
    assert!(!Builtin::Plot.is_stateful_call());
    assert!(!Builtin::Close.is_stateful_call());
}

#[test]
fn rejections_name_their_reason() {
    let (code, message) = rejection_of("request.security").expect("rejected");
    assert_eq!(code, crate::error::ErrorCode::PineNoSecurity);
    assert!(message.contains("activity-sampled"));
    assert!(rejection_of("strategy.entry").is_some());
    assert!(rejection_of("array.new_float").is_some());
    assert!(rejection_of("dayofweek").is_none());
    assert!(rejection_of("close").is_none());
}

#[test]
fn did_you_mean_catches_typos_not_garbage() {
    assert_eq!(did_you_mean("ta.emma"), Some("ta.ema"));
    assert_eq!(did_you_mean("colse"), Some("close"));
    assert_eq!(did_you_mean("qwertyuiop"), None);
}
