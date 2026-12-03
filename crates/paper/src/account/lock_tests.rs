// The account's doors to the trading lock: every entry door refuses while
// the lock stands, every reducing door goes, a close is counted where it is
// journaled, and the journal's files are not where the lock reads its day.

use quantick_engine::civil::CivilDate;
use quantick_trading::{EntryKind, RejectReason};

use super::*;
use crate::scratch::ScratchDir;
use crate::trading_lock::{LockHandle, LockMode, LockRules, TradingLock, Verdict};

fn print(agg_id: u64, price: i64) -> Trade {
    Trade {
        agg_id,
        timestamp_ms: i64::try_from(agg_id).expect("small test ids") * 1000,
        price: Decimal::from(price),
        quantity: Decimal::ONE,
        side: Side::Buy,
    }
}

fn env(quantity: i64) -> AccountEnv {
    AccountEnv {
        ruler_levels: None,
        form: TicketForm {
            quantity: Ok(Decimal::from(quantity)),
            offsets: Some((None, None)),
        },
    }
}

/// Long 1 at 100 with a buy limit working at 80, after a partial exit of
/// -10 points passed a daily limit of 5: the lock stands on SIM.
fn locked_account(dir: &ScratchDir, mode: LockMode) -> (PaperAccount, LockHandle) {
    let mut rules = LockRules {
        mode,
        ..LockRules::default()
    };
    rules.daily_loss.enabled = true;
    rules.daily_loss.limit_points = Decimal::from(5);
    let lock = LockHandle::new(TradingLock::new(rules, None));
    lock.tell(0, CivilDate::from_ymd(2026, 12, 3));
    let mut account = PaperAccount::with_trades_dir(dir.path().to_path_buf());
    account.set_symbol("LOCKX");
    account.set_trading_lock(lock.clone());
    account.seed(&print(0, 100));
    account.market(Side::Buy, Decimal::from(100), Bracket::none(), &env(2));
    account.on_trade(&print(1, 100));
    assert!(account.place_resting(
        Side::Buy,
        EntryKind::Limit,
        Decimal::from(80),
        Bracket::none(),
        &env(1)
    ));
    let events = account.dispatch(Command::ClosePartial {
        quantity: Decimal::ONE,
    });
    account.handle_events(events);
    account.on_trade(&print(2, 90));
    assert_eq!(account.session_trades().len(), 1, "the partial exit closed");
    let _ = account.take_toast();
    (account, lock)
}

type Door = fn(&mut PaperAccount) -> bool;

#[test]
fn entry_doors_refuse_and_reducing_doors_go_while_the_lock_stands() {
    let cases: [(&str, Door, bool); 10] = [
        (
            "a market buy",
            |account| account.market(Side::Buy, Decimal::from(90), Bracket::none(), &env(1)),
            false,
        ),
        (
            "a resting buy",
            |account| {
                account.place_resting(
                    Side::Buy,
                    EntryKind::Limit,
                    Decimal::from(85),
                    Bracket::none(),
                    &env(1),
                )
            },
            false,
        ),
        (
            "a named buy",
            |account| {
                account
                    .try_place_intent(OrderIntent::market(Side::Buy, Decimal::ONE))
                    .is_ok()
            },
            false,
        ),
        (
            "a reversal",
            |account| account.try_reverse_position(Bracket::none()).is_ok(),
            false,
        ),
        (
            "a strategy's buy",
            |account| {
                let events = account.apply_strategy_command(Command::PlaceMarket {
                    side: Side::Buy,
                    quantity: Decimal::ONE,
                    bracket: Bracket::none(),
                });
                events
                    != [VenueEvent::Rejected(RejectReason::Blocked(
                        STRATEGY_ENTRY_LOCKED,
                    ))]
            },
            false,
        ),
        (
            "a reprice of the working buy",
            |account| {
                let id = account.working_orders()[0].id;
                !account.amend_order_price(id, Decimal::from(85)).is_empty()
            },
            false,
        ),
        (
            "a market sell of the open contract",
            |account| account.market(Side::Sell, Decimal::from(90), Bracket::none(), &env(1)),
            true,
        ),
        (
            "a named sell of the open contract",
            |account| {
                account
                    .try_place_intent(OrderIntent::market(Side::Sell, Decimal::ONE))
                    .is_ok()
            },
            true,
        ),
        (
            "a cancel of the working buy",
            |account| {
                let id = account.working_orders()[0].id;
                !account.cancel_order(id).is_empty()
            },
            true,
        ),
        (
            "a close",
            |account| {
                let _ = account.close_position();
                account.on_trade(&print(3, 90));
                account.position_summary().is_none()
            },
            true,
        ),
    ];
    for (name, door, goes) in cases {
        let dir = ScratchDir::new("account-lock-doors");
        let (mut account, _lock) = locked_account(&dir, LockMode::Refuse);
        assert_eq!(door(&mut account), goes, "{name}");
        let toast = account.take_toast().unwrap_or_default();
        let named = toast.contains("day loss -10 passed your limit of -5 pts");
        let typed =
            name.contains("named") || name.contains("reversal") || name.contains("strategy");
        assert_eq!(named, !goes && !typed, "{name}: {toast}");
    }
}

#[test]
fn a_warned_entry_goes_and_says_the_breach_over_its_fill() {
    let dir = ScratchDir::new("account-lock-warn");
    let (mut account, _lock) = locked_account(&dir, LockMode::Warn);
    assert!(account.market(Side::Buy, Decimal::from(90), Bracket::none(), &env(1)));
    assert_eq!(
        account.take_toast().as_deref(),
        Some(
            "SIM: lock warning - day loss -10 passed your limit of -5 pts - no entries until the next session"
        ),
    );
}

#[test]
fn deleting_the_journal_leaves_the_day_as_it_was() {
    let dir = ScratchDir::new("account-lock-history");
    let (mut account, lock) = locked_account(&dir, LockMode::Refuse);
    let before = lock.report();
    assert_eq!(
        before.routes[0].result_points, "-10",
        "the close was counted"
    );
    std::fs::remove_dir_all(dir.path().join("LOCKX")).expect("the journal folder existed");
    assert_eq!(lock.report(), before);
    assert!(matches!(
        lock.judge(crate::route::Route::Sim, None),
        Verdict::Refuse(_)
    ));
    assert!(!account.market(Side::Buy, Decimal::from(90), Bracket::none(), &env(1)));
}
