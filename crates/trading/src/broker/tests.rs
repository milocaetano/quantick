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
fn an_unreadable_mode_is_the_last_one_read_of_its_own_login_and_server() {
    use TradeMode::{Demo, Real, Unknown};
    let mut modes = ModesRead::default();
    let other_login = |mode| AccountFacts {
        login: 7,
        ..on(mode)
    };
    let other_server = |mode| AccountFacts {
        server: "Broker-Demo".to_owned(),
        ..on(mode)
    };
    for (what, mut facts, kept, first) in [
        ("none known", on(Unknown), Unknown, false),
        ("first read", on(Demo), Demo, true),
        ("another login", other_login(Unknown), Unknown, false),
        ("another server", other_server(Real), Real, true),
        ("back after them", on(Unknown), Demo, false),
        ("read again as real", on(Real), Real, false),
        ("unreadable after real", on(Unknown), Real, false),
    ] {
        assert_eq!(modes.keep(&mut facts), first, "{what}");
        assert_eq!(facts.trade_mode, kept, "{what}");
    }
}
