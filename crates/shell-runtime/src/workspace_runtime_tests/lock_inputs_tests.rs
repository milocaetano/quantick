//! The form of a lock script's inputs over a workspace: what its Apply sends is
//! `trade.lock.script.inputs.set`, and a refusal stays beside the draft.

use quantick_control::error::ControlError;
use quantick_control_handlers::lend::Lend;
use quantick_control_wire::command::Invoke;
use quantick_indicators::InputValue;
use quantick_ui_model::lock_inputs_form::LockInputsForm;
use serde_json::json;

use super::lock_calls_tests::Host;
use super::*;
use crate::hand_calls::{Hand, HandResult, settle_lock_inputs as settle};
use crate::lock_inputs::{LockForm, LockForms, rows, shown};

impl Hand for Host {
    fn invoke(&mut self, call: Invoke) -> HandResult {
        let answer = Self::invoke(self, call.id, &call.input);
        answer.map_err(|(refused, _)| ControlError::invalid_request(refused))
    }
}

impl Lend<LockForms> for Host {
    fn lend(&mut self) -> LockForm<'_> {
        LockForm {
            locks: &self.desk.runtime.watched_locks,
            open: &mut self.desk.runtime.lock_inputs,
        }
    }
}

#[test]
fn apply_sets_the_inputs_by_the_named_call_and_keeps_a_refused_draft() {
    let _healthy = super::lock_count_tests::healthy();
    let home = ScratchDir::new("lock-inputs-form");
    home.write(
        "library/few.js",
        r#"lock("Few", {}, () => {}); const few = input.int("Few", 1, { key: "few", min: 0 });"#,
    );
    let mut host = Host::open(&home);
    let few = json!({ "script": "few.js" });
    host.invoke("trade.lock.script.watch", &few)
        .expect("a lock");
    assert_eq!(rows(&mut host).len(), 1);
    assert!(shown(&mut host).is_none(), "not open");
    host.desk.runtime.lock_inputs =
        LockInputsForm::open(&host.desk.runtime.watched_locks, "few.js");
    // What is typed, what is kept then, and whether it was refused.
    for (typed, kept, refused) in [(4, 4, false), (-1, 4, true)] {
        let mut form = shown(&mut host).expect("open");
        form.edit(0, InputValue::Int(typed));
        settle(&mut host, form, true, true);
        let form = shown(&mut host).expect("still open");
        assert_eq!((form.dirty(), form.error.is_some()), (refused, refused));
        let locks = host.desk.runtime.watched_locks.watch.locks();
        assert_eq!(locks[0].inputs.common, [InputValue::Int(kept)]);
        settle(&mut host, form, true, false);
    }
    let form = shown(&mut host).expect("open");
    settle(&mut host, form, false, false);
    assert!(shown(&mut host).is_none(), "closed");
}
