//! The account's name: login, server and trade mode.

use super::*;

fn on(trade_mode: TradeMode) -> AccountFacts {
    AccountFacts {
        login: 51_234_567,
        server: "Broker-Live".to_owned(),
        company: "Broker".to_owned(),
        trade_mode,
        margin_mode: MarginMode::Netting,
        balance: None,
        currency: "USD".to_owned(),
    }
}

#[test]
fn the_trade_mode_is_part_of_the_accounts_name() {
    use TradeMode::{Contest, Demo, Real, Unknown};
    for (one, other, same) in [
        (Demo, Demo, true),
        (Real, Real, true),
        (Demo, Real, false),
        (Demo, Contest, false),
        (Contest, Real, false),
        (Unknown, Real, true),
        (Unknown, Demo, false),
        (Unknown, Contest, false),
    ] {
        let case = format!("{one:?} and {other:?}");
        assert_eq!(on(one).same_account(&on(other)), same, "{case}");
        assert_eq!(on(other).same_account(&on(one)), same, "{case}");
    }
}

#[test]
fn an_unreadable_mode_keeps_the_last_one_of_the_same_login_and_server() {
    use TradeMode::{Demo, Real, Unknown};
    let other_login = AccountFacts {
        login: 7,
        ..on(Demo)
    };
    let other_server = AccountFacts {
        server: "Broker-Demo".to_owned(),
        ..on(Demo)
    };
    for (what, read, last, kept) in [
        ("unreadable after demo", Unknown, on(Demo), Demo),
        ("unreadable after real", Unknown, on(Real), Real),
        ("readable", Real, on(Demo), Real),
        ("none known", Unknown, on(Unknown), Unknown),
        ("another login", Unknown, other_login, Unknown),
        ("another server", Unknown, other_server, Unknown),
    ] {
        let mut facts = on(read);
        facts.keep_mode_of(&last);
        assert_eq!(facts.trade_mode, kept, "{what}");
    }
}
