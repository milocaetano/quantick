//! Two presses before the first is answered: the account ends where the
//! trader asked, and no exit opens the other side. The broker venue's own
//! half is `crates/broker-mt5/tests/presses_in_flight.rs`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use quantick_engine::{Side, Trade};
use quantick_paper::PaperAccount;
use quantick_paper::account::{EntryRefusal, REVERSE_WAITS};
use quantick_paper::desk::Desk;
use quantick_trading::{Bracket, OrderIntent};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;

quantick_test_support::scratch!();

#[derive(Debug, Clone, Copy)]
enum Press {
    Buy,
    Sell,
    Reverse,
    Close,
    Flatten,
}

fn press(account: &mut PaperAccount, press: Press) {
    let market = |side| OrderIntent::market(side, Decimal::ONE);
    match press {
        Press::Buy => drop(account.try_place_intent(market(Side::Buy))),
        Press::Sell => drop(account.try_place_intent(market(Side::Sell))),
        Press::Reverse => drop(account.try_reverse_position(Bracket::none())),
        Press::Close => drop(account.close_position()),
        Press::Flatten => drop(account.flatten()),
    }
}

fn print(account: &mut PaperAccount, agg_id: u64) {
    account.on_trade(&Trade {
        agg_id,
        timestamp_ms: i64::try_from(agg_id).unwrap() * 100,
        price: Decimal::from(10_000),
        quantity: Decimal::ONE,
        side: Side::Buy,
    });
}

fn net(account: &PaperAccount) -> i64 {
    account.position_summary().map_or(0, |open| {
        let quantity = open.quantity.to_i64().unwrap();
        if open.side == Side::Buy {
            quantity
        } else {
            -quantity
        }
    })
}

#[test]
fn two_presses_before_the_first_fill_end_where_the_trader_asked() {
    use Press::{Buy, Close, Flatten, Reverse, Sell};
    let mut wrong = vec![];
    for (start, presses, want) in [
        (1, [Reverse, Reverse], -1),
        (1, [Reverse, Flatten], 0),
        (1, [Reverse, Close], 0),
        (1, [Close, Reverse], 0),
        (1, [Flatten, Reverse], 0),
        (1, [Sell, Flatten], 0),
        (1, [Sell, Close], 0),
        (1, [Sell, Reverse], 0),
        (1, [Buy, Flatten], 0),
        (1, [Buy, Reverse], 2),
        (1, [Close, Close], 0),
        (1, [Flatten, Flatten], 0),
        (1, [Close, Flatten], 0),
        (0, [Buy, Flatten], 0),
        (0, [Buy, Buy], 2),
        (0, [Sell, Sell], -2),
    ] {
        let dir = ScratchDir::new("presses-in-flight");
        let mut account = PaperAccount::with_trades_dir(dir.join("paper"));
        print(&mut account, 1);
        if start == 1 {
            press(&mut account, Buy);
            print(&mut account, 2);
        }
        assert_eq!(net(&account), start);
        for which in presses {
            press(&mut account, which);
        }
        for agg_id in 3..6 {
            print(&mut account, agg_id);
        }
        if net(&account) != want {
            wrong.push(format!(
                "{start} {presses:?}: {}, not {want}",
                net(&account)
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Every surface reads why Reverse is off, and the exits stay on.
#[test]
fn reverse_says_why_it_is_off_while_an_order_is_on_its_way() {
    let dir = ScratchDir::new("reverse-waits");
    let mut account = PaperAccount::with_trades_dir(dir.join("paper"));
    let desk = Desk::default();
    print(&mut account, 1);
    press(&mut account, Press::Buy);
    print(&mut account, 2);
    assert!(desk.position_actions(&account).reverse_ready());
    press(&mut account, Press::Reverse);
    let may = desk.position_actions(&account);
    assert_eq!(may.reverse_hover(), REVERSE_WAITS);
    assert!(may.exits);
    assert_eq!(
        desk.trade_bar(&account, "Shift+R").reverse_hover,
        REVERSE_WAITS
    );
    assert_eq!(
        account.try_reverse_position(Bracket::none()),
        Err(EntryRefusal::ReverseWaits)
    );
    account.reverse_position(Bracket::none());
    let said = account.take_notice().unwrap().words;
    assert!(said.contains(REVERSE_WAITS), "{said}");
    print(&mut account, 3);
    assert_eq!(net(&account), -1);
    assert!(desk.position_actions(&account).reverse_ready());
}
