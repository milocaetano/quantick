use super::kernel_handler;
use crate::builtins::Builtin;

#[test]
fn every_stateful_builtin_has_a_kernel_handler_and_no_other_does() {
    let mut stateful = 0;
    for name in Builtin::all_names() {
        let builtin = Builtin::lookup(name).expect("every listed name resolves");
        assert_eq!(
            kernel_handler(builtin).is_some(),
            builtin.is_stateful_call(),
            "{name}: the kernel dispatch table and is_stateful_call disagree"
        );
        stateful += usize::from(builtin.is_stateful_call());
    }
    assert!(stateful > 0, "the builtin table lists stateful kernels");
}
