//! `trade.lock.list` without a chart: a refusal, never an empty list.

use super::*;
use crate::test_support::{FakeAccess, FakeWindow};

struct Host(LockList);

impl Lend<LockLists> for Host {
    fn lend(&mut self) -> LockList {
        self.0.clone()
    }
}

#[test]
fn with_no_chart_the_call_refuses_and_over_one_it_answers_its_account() {
    let mut registry: ActionRegistry<Host, FakeAccess> = ActionRegistry::new();
    register(&mut registry).expect("docks");
    let action = registry.lookup(LIST_CAPABILITY_ID, 1).expect("docked");
    let call = |list: LockList| {
        (action.handler)(
            &mut Host(list),
            &mut FakeAccess::default(),
            &FakeWindow::trader(),
            &serde_json::json!({}),
        )
    };
    assert_eq!(call(LockList::default()), Err(no_chart_open()));
    let over_one = LockList {
        account: Some("sim".to_owned()),
        ..LockList::default()
    };
    let answer = call(over_one).expect("a chart");
    assert_eq!(answer["account"], "sim");
    assert_eq!(answer["locks"], serde_json::json!([]));
}
