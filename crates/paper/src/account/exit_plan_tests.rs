use quantick_trading::OrderIntent;

use super::super::tests::{account, plain_env, print};
use super::*;
use crate::account::EntryRefusal;
use crate::order_strategies::StrategyRow;
use crate::scratch::ScratchDir;

/// A plan closing `share` percent with a 20-tick stop and target.
fn plan(share: i64) -> OrderStrategy {
    OrderStrategy {
        name: "Partial".to_owned(),
        rows: vec![StrategyRow {
            share_percent: Decimal::from(share),
            gain_ticks: Some(20),
            loss_ticks: Some(20),
            gain_points: None,
            loss_points: None,
        }],
    }
}

/// Seeded at 100, the plan selected.
fn selected(dir: &ScratchDir, share: i64) -> PaperAccount {
    let mut account = account(dir, "EXITX");
    account.seed(&print(0, 100));
    account.add_order_strategy(plan(share));
    account.choose_exit(ExitChoice::Plan(0));
    account
}

fn typed() -> Bracket {
    Bracket::whole(Some(Decimal::from(90)), Some(Decimal::from(110)))
}

fn long_two(account: &mut PaperAccount) {
    account.choose_exit(ExitChoice::None);
    let price = Decimal::from(100);
    let env = AccountEnv {
        form: crate::account::TicketForm {
            quantity: Ok(Decimal::TWO),
            offsets: None,
        },
        ..plain_env()
    };
    assert!(account.market(Side::Buy, price, Bracket::none(), &env));
    account.on_trade(&print(1, 100));
    account.choose_exit(ExitChoice::Plan(0));
}

#[test]
fn an_invalid_plan_refuses_every_entry_on_each_side() {
    let dir = ScratchDir::new("exit-invalid");
    let mut account = selected(&dir, 80);
    for (side, resting) in [(Side::Buy, 90), (Side::Sell, 110)] {
        let price = Decimal::from(100);
        let env = plain_env();
        assert!(!account.market(side, price, typed(), &env), "{side:?}");
        assert!(!account.place_resting(
            side,
            quantick_trading::EntryKind::Limit,
            Decimal::from(resting),
            typed(),
            &env,
        ));
        assert_eq!(account.entry_as_sent(side, price, typed(), &env), None);
        let said = account.exit_refusal(side, price, Some(Decimal::ONE), false, &env);
        assert!(
            said.is_some_and(|said| said.contains("close 80%")),
            "{side:?}"
        );
    }
    assert!(account.working_orders().is_empty(), "nothing fell through");
    assert!(account.is_flat());
}

#[test]
fn an_order_that_only_reduces_still_goes_and_one_that_turns_does_not() {
    let dir = ScratchDir::new("exit-reducing");
    let mut account = selected(&dir, 80);
    long_two(&mut account);
    let price = Decimal::from(100);
    let env = plain_env();
    assert!(!account.market(Side::Buy, price, typed(), &env), "adds");
    assert!(matches!(
        account.try_reverse_position(Bracket::none()),
        Err(EntryRefusal::Plan(_))
    ));
    assert_eq!(
        account.exit_refusal(Side::Sell, price, Some(Decimal::from(3)), false, &env),
        account.exit_refusal(Side::Buy, price, Some(Decimal::from(3)), false, &env),
        "past flat it opens"
    );
    assert!(account.market(Side::Sell, price, typed(), &env), "reduces");
    account.on_trade(&print(2, 100));
    let held = account.venue().position().map(|open| open.quantity);
    assert_eq!(held, Some(Decimal::ONE));
}

#[test]
fn a_resting_order_that_would_only_reduce_is_refused_and_the_market_one_passes() {
    let dir = ScratchDir::new("exit-resting");
    let mut account = selected(&dir, 80);
    long_two(&mut account);
    let (price, above) = (Decimal::from(100), Decimal::from(110));
    let env = plain_env();
    let kind = quantick_trading::EntryKind::Limit;
    assert!(!account.place_resting(Side::Sell, kind, above, Bracket::none(), &env));
    assert_eq!(
        account.entry_as_sent(Side::Sell, above, typed(), &env),
        None
    );
    assert!(
        account.working_orders().is_empty(),
        "nothing to outlive the long"
    );
    assert!(account.market(Side::Sell, price, Bracket::none(), &env));
}

#[test]
fn the_rulers_levels_do_not_use_the_plan() {
    let dir = ScratchDir::new("exit-ruler");
    let mut account = selected(&dir, 80);
    let env = AccountEnv {
        ruler_levels: Some((Decimal::from(95), Decimal::from(105))),
        ..plain_env()
    };
    let price = Decimal::from(100);
    let (_, bracket) = (account.entry_as_sent(Side::Buy, price, typed(), &env)).expect("goes");
    assert_eq!(bracket.stop_loss(), Some(Decimal::from(95)));
    assert!(account.market(Side::Buy, price, typed(), &env));
}

#[test]
fn each_choice_rests_exactly_its_own_exits() {
    let dir = ScratchDir::new("exit-choices");
    let mut account = selected(&dir, 100);
    let price = Decimal::from(100);
    let env = plain_env();
    let resolved = plan(100)
        .resolve(Side::Buy, price, Decimal::ONE, account.tick())
        .expect("valid");
    for (choice, expected) in [
        (ExitChoice::Plan(0), resolved),
        (ExitChoice::Manual, typed()),
        (ExitChoice::None, Bracket::none()),
    ] {
        account.choose_exit(choice);
        let sent = account.entry_as_sent(Side::Buy, price, typed(), &env);
        assert_eq!(sent, Some((Decimal::ONE, expected)), "{choice:?}");
    }
    let events = account.place_intent(OrderIntent::market(Side::Buy, Decimal::ONE));
    assert!(!events.is_empty(), "a named order goes as stated");
}
