// The app starts again while the lock's close is due: the day keeps that it
// fired, and nothing is sent on any account.

use quantick_trading::LinkState;

use super::*;

#[test]
fn a_restart_with_a_close_due_sends_nothing_anywhere_and_keeps_the_day_closed() {
    for login in [51_234_567, 7] {
        let dir = ScratchDir::new("account-lock-restart-due");
        let (mut account, lock, script) = long_on(&dir, TradeMode::Real);
        script.borrow_mut().link = Some(LinkState::Lost);
        account.on_trade(&print(3, 8_900));
        assert_eq!(script.borrow().flattens, 0);
        let day = lock.take_changed().expect("the day is saved");
        drop(account);

        let (mut account, _old, script) = long_on(&dir, TradeMode::Real);
        let again = LockHandle::new(TradingLock::new(budget_rules(LockMode::Refuse), Some(day)));
        again.tell(0, CivilDate::from_ymd(2026, 12, 3), ClockTime::hm(9, 0));
        account.set_trading_lock(again.clone());
        script.borrow_mut().login = Some(login);
        script.borrow_mut().loses_flattens = true;
        for at in 1..30 {
            let _ = frame(&mut account, at * 1_000);
            account.on_trade(&print(100 + at as u64, 8_900));
        }
        assert_eq!(script.borrow().flattens, 0, "on {login}");
        assert!(!matches!(account.lock_standing(), Verdict::Pass));
        let _ = account.flatten();
        assert_eq!(script.borrow().flattens, 1, "his own press goes");
    }
}
