//! The calls over a desk with a question standing. What stands, and what a yes
//! does, are the session's and the trading lock's tests.

use std::time::Instant;

use quantick_engine::civil::CivilDate;
use quantick_paper::PaperAccount;
use quantick_paper::plugin_api::Answer;
use quantick_paper::plugin_api::notices::{Tighten, YesNo};
use quantick_paper::trading_lock::{ClockTime, LockHandle, LockRules, TradingLock};
use serde_json::{Value, json};

use super::*;
use crate::test_support::{DeskWindow, FakeAccess, FakeWindow};

fn desk() -> DeskWindow {
    let scratch = crate::scratch::ScratchDir::new("plugin-notice");
    let mut account = PaperAccount::with_trades_dir(scratch.path().join("paper"));
    account.set_symbol("LOCKX");
    let lock = LockHandle::new(TradingLock::new(LockRules::default(), None));
    lock.tell(0, CivilDate::from_ymd(2026, 12, 28), ClockTime::hm(9, 0));
    account.set_trading_lock(lock);
    let mut window = DeskWindow::new(account);
    window.scratch = Some(scratch);
    window
}

fn pause() -> YesNo {
    YesNo {
        by: "risk.js".to_owned(),
        id: "pause".to_owned(),
        text: "Pause for 15 minutes?".to_owned(),
        seconds: 10,
        yes: "Pause".to_owned(),
        no: "Not now".to_owned(),
        on_yes: Tighten::Pause { minutes: 15 },
    }
}

#[test]
fn an_agent_reads_the_question_and_answers_it_once_as_the_buttons_do() {
    let mut registry = ActionRegistry::<DeskWindow, FakeAccess>::new();
    register(&mut registry).unwrap();
    let mut access = FakeAccess::with_budget(0);
    let trader = FakeWindow::trader();
    let mut call = |window: &mut DeskWindow, id: &str, input: Value| {
        let call = registry.lookup(id, 1).expect(id);
        (call.handler)(window, &mut access, &trader, &input)
    };
    for (press, paused) in [("yes", true), ("no", false)] {
        let mut window = desk();
        let now = Instant::now();
        window.desk.paper.settle_lock_words(now, 0, true);
        let nothing = call(&mut window, READ_CAPABILITY_ID, json!({})).unwrap();
        assert_eq!(nothing, json!({}));
        assert!(window.desk.paper.ask_on_strip(pause(), now));
        let read = call(&mut window, READ_CAPABILITY_ID, json!({})).unwrap();
        assert_eq!(
            read["question"],
            json!({
                "id": "pause", "lock": "risk.js", "text": "Pause for 15 minutes?",
                "yes": "Pause", "no": "Not now",
                "on_yes": "no new entries for 15 min", "seconds_left": 10,
            })
        );
        let other = json!({ "id": "other", "answer": press });
        assert!(call(&mut window, ANSWER_CAPABILITY_ID, other).is_err());
        let by_hand = answer("pause", press == "yes");
        assert_eq!(by_hand.id, ANSWER_CAPABILITY_ID);
        let input = json!({ "id": "pause", "answer": press });
        assert_eq!(by_hand.input, input);
        let after = call(&mut window, ANSWER_CAPABILITY_ID, input.clone()).unwrap();
        assert_eq!(after, json!({}), "it left the strip");
        let standing = window.desk.paper.account().entry_standing();
        assert_eq!(matches!(standing, Answer::Refuse(_)), paused, "{press}");
        assert!(call(&mut window, ANSWER_CAPABILITY_ID, input).is_err());
    }
}
