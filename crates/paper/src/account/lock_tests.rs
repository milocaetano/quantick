// The account's doors to the trading lock: every entry door refuses while
// the lock stands, every reducing door goes, the size counts every order
// already on its way, a reprice is measured where it lands, a close is
// counted where it is journaled — parked broker included — and the
// journal's files are not where the lock reads its day.

use quantick_engine::civil::CivilDate;
use quantick_trading::{EntryKind, RejectReason, TradeMode};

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

/// A SIM account marked at 100 that answers to a lock under `rules`. Its
/// journals sit one folder down, so a broker's sibling `real-trades` stays
/// inside `dir` too.
fn account_under(dir: &ScratchDir, rules: LockRules) -> (PaperAccount, LockHandle) {
    let lock = LockHandle::new(TradingLock::new(rules, None));
    lock.tell(0, CivilDate::from_ymd(2026, 12, 3));
    let mut account = PaperAccount::with_trades_dir(dir.path().join("paper"));
    account.set_symbol("LOCKX");
    account.set_trading_lock(lock.clone());
    account.seed(&print(0, 100));
    (account, lock)
}

fn rest_buy(account: &mut PaperAccount, price: i64, bracket: Bracket) -> bool {
    account.place_resting(
        Side::Buy,
        EntryKind::Limit,
        Decimal::from(price),
        bracket,
        &env(1),
    )
}

/// Long 1 at 100 with a buy limit working at 80, after a partial exit of
/// -10 points passed a daily limit of 5, a point a contract: the lock
/// stands on SIM.
fn locked_account(dir: &ScratchDir, mode: LockMode) -> (PaperAccount, LockHandle) {
    let mut rules = LockRules {
        mode,
        ..LockRules::default()
    };
    rules.daily_loss.enabled = true;
    rules.daily_loss.limit_points = Decimal::from(5);
    rules.daily_loss.contract_margin_points = Decimal::ONE;
    rules.daily_loss.final_contract_points = Decimal::ONE;
    let (mut account, lock) = account_under(dir, rules);
    account.market(Side::Buy, Decimal::from(100), Bracket::none(), &env(2));
    account.on_trade(&print(1, 100));
    assert!(rest_buy(&mut account, 80, Bracket::none()));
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

/// Whether a refusal comes back typed to its caller rather than toasted.
const TYPED: bool = true;

#[test]
fn entry_doors_refuse_and_reducing_doors_go_while_the_lock_stands() {
    let cases: [(&str, Door, bool, bool); 10] = [
        (
            "a market buy",
            |account| account.market(Side::Buy, Decimal::from(90), Bracket::none(), &env(1)),
            false,
            !TYPED,
        ),
        (
            "a resting buy",
            |account| rest_buy(account, 85, Bracket::none()),
            false,
            !TYPED,
        ),
        (
            "a named buy",
            |account| {
                account
                    .try_place_intent(OrderIntent::market(Side::Buy, Decimal::ONE))
                    .is_ok()
            },
            false,
            TYPED,
        ),
        (
            "a reversal",
            |account| account.try_reverse_position(Bracket::none()).is_ok(),
            false,
            TYPED,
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
            TYPED,
        ),
        (
            "a reprice of the working buy",
            |account| {
                let id = account.working_orders()[0].id;
                !account.amend_order_price(id, Decimal::from(85)).is_empty()
            },
            false,
            !TYPED,
        ),
        (
            "a market sell of the open contract",
            |account| account.market(Side::Sell, Decimal::from(90), Bracket::none(), &env(1)),
            true,
            !TYPED,
        ),
        (
            "a named sell of the open contract",
            |account| {
                account
                    .try_place_intent(OrderIntent::market(Side::Sell, Decimal::ONE))
                    .is_ok()
            },
            true,
            TYPED,
        ),
        (
            "a cancel of the working buy",
            |account| {
                let id = account.working_orders()[0].id;
                !account.cancel_order(id).is_empty()
            },
            true,
            !TYPED,
        ),
        (
            "a close",
            |account| {
                let _ = account.close_position();
                account.on_trade(&print(3, 90));
                account.position_summary().is_none()
            },
            true,
            !TYPED,
        ),
    ];
    for (name, door, goes, typed) in cases {
        let dir = ScratchDir::new("account-lock-doors");
        let (mut account, _lock) = locked_account(&dir, LockMode::Refuse);
        assert_eq!(door(&mut account), goes, "{name}");
        let toast = account.take_toast().unwrap_or_default();
        let named = toast.contains("day loss -10 passed your limit of -5 pts");
        assert_eq!(named, !goes && !typed, "{name}: {toast}");
    }
}

#[test]
fn the_size_counts_every_order_already_working_or_in_flight() {
    let mut rules = LockRules::default();
    rules.max_size.enabled = true;
    let dir = ScratchDir::new("account-lock-stacked");
    let (mut account, _lock) = account_under(&dir, rules.clone());
    assert!(rest_buy(&mut account, 90, Bracket::none()));
    assert!(
        rest_buy(&mut account, 85, Bracket::none()),
        "two resting: 2 contracts"
    );
    assert!(
        !rest_buy(&mut account, 80, Bracket::none()),
        "a third stacks to 3"
    );
    assert_eq!(
        account.take_toast().as_deref(),
        Some("SIM: this order leaves 3 contracts open - your max size is 2"),
    );

    let dir = ScratchDir::new("account-lock-in-flight");
    let (mut account, _lock) = account_under(&dir, rules);
    let buy = |quantity| OrderIntent::market(Side::Buy, Decimal::from(quantity));
    assert!(account.try_place_intent(buy(2)).is_ok(), "2 from flat");
    assert_eq!(
        account.venue().in_flight(),
        1,
        "it waits for the next print"
    );
    assert!(
        matches!(account.try_place_intent(buy(1)), Err(EntryRefusal::Lock(_))),
        "a second press before the fill stacks to 3",
    );
}

#[test]
fn a_reprice_measures_the_stop_from_where_the_order_lands() {
    let mut rules = LockRules::default();
    rules.stop.enabled = true;
    rules.stop.max_points_per_contract = Decimal::from(10);
    let dir = ScratchDir::new("account-lock-reprice");
    let (mut account, _lock) = account_under(&dir, rules);
    let stop_at_90 = Bracket::whole(Some(Decimal::from(90)), None);
    assert!(
        rest_buy(&mut account, 95, stop_at_90),
        "5 pts from its stop"
    );
    let id = account.working_orders()[0].id;
    assert!(
        account.amend_order_price(id, Decimal::from(105)).is_empty(),
        "15 pts away"
    );
    assert_eq!(
        account.take_toast().as_deref(),
        Some("SIM: this entry's stop is 15 pts away per contract - over your limit of 10 pts"),
    );
    assert!(
        !account.amend_order_price(id, Decimal::from(99)).is_empty(),
        "9 pts away"
    );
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
fn a_close_at_a_parked_broker_counts_on_its_route() {
    let dir = ScratchDir::new("account-lock-parked");
    let (mut account, lock) = locked_account(&dir, LockMode::Refuse);
    let trade = account.session_trades()[0].clone();
    let (venue, script) = crate::fake_broker::broker(TradeMode::Demo);
    account.attach_broker(venue);
    account.park_broker();
    script.borrow_mut().on_tick.push(VenueEvent::Closed {
        trade,
        broker_account: Some(TradeMode::Demo),
    });
    let _ = account.poll_broker(0);
    let report = lock.report();
    let demo = &report.routes[1];
    assert_eq!(
        (demo.route.as_str(), demo.result_points.as_str()),
        ("demo", "-10")
    );
    assert_eq!(report.routes[0].result_points, "-10", "SIM kept its own");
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
    std::fs::remove_dir_all(dir.path().join("paper/LOCKX")).expect("the journal folder existed");
    assert_eq!(lock.report(), before);
    assert!(matches!(
        lock.judge(crate::route::Route::Sim, None),
        Verdict::Refuse(_)
    ));
    assert!(!account.market(Side::Buy, Decimal::from(90), Bracket::none(), &env(1)));
}

#[test]
fn the_entry_buttons_wear_the_rule_that_stands_or_say_its_warning() {
    let desk = crate::desk::Desk::default();
    let dir = ScratchDir::new("account-lock-bar");
    let (account, _lock) = locked_account(&dir, LockMode::Refuse);
    let bar = desk.trade_bar(&account, "Shift+R");
    assert!(bar.rule_locked);
    assert_eq!(
        bar.blocked.as_deref(),
        Some(
            "locked by your day loss limit rule - day loss -10 passed your limit of -5 pts - no entries until the next session"
        ),
    );
    let actions = desk.position_actions(&account);
    assert_eq!(
        actions.reverse_block, bar.blocked,
        "reverse opens a position"
    );

    let dir = ScratchDir::new("account-lock-bar-warn");
    let (account, _lock) = locked_account(&dir, LockMode::Warn);
    let bar = desk.trade_bar(&account, "Shift+R");
    assert_eq!(
        (bar.blocked, bar.rule_locked),
        (None, false),
        "warn lets it go"
    );
    assert!(
        bar.buy.hover.starts_with(
            "lock warning - your day loss limit rule - day loss -10 passed your limit of -5 pts"
        ),
        "{}",
        bar.buy.hover
    );
}

#[path = "lock_budget_tests.rs"]
mod lock_budget_tests;
