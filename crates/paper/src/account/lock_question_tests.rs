// What each door records for a script lock: one question for every new entry
// or loosened stop that goes, none for anything else, with the facts as they
// stood before the order was sent and a reason for each one not known.

use proptest::prelude::*;
use quantick_trading::{LinkState, Order, OrderRole};

use super::*;
use crate::trading_lock::DayUnknown;

const STOP_LOOSENED: QuestionKind = QuestionKind::StopLoosened(BracketTarget::Position);

/// Recording from here on, with nothing said before.
fn recording(mut account: PaperAccount) -> PaperAccount {
    let _ = account.take_toast();
    account.record_lock_questions(true);
    account
}

/// A rung of one contract for each of `stops`, so each rests its own orders.
fn rungs(stops: [Option<i64>; 2]) -> Bracket {
    let mut parts: Vec<_> = ladder(stops).parts().copied().collect();
    for part in &mut parts {
        part.quantity = Some(Decimal::ONE);
    }
    Bracket::ladder(&parts).expect("two parts")
}

fn questions(account: &mut PaperAccount) -> Vec<LockQuestion> {
    account.take_lock_questions().0
}

/// The one question waiting.
fn only(account: &mut PaperAccount, name: &str) -> LockQuestion {
    let mut asked = questions(account);
    assert_eq!(asked.len(), 1, "{name}: {asked:?}");
    asked.remove(0)
}

/// Long 2 at 100 under `bracket`, with a buy limit of 1 at 90 stopped at 85.
fn long_two(dir: &ScratchDir, bracket: Bracket) -> PaperAccount {
    let (mut account, _lock) = account_under(dir, LockRules::default());
    assert!(account.market(Side::Buy, Decimal::from(100), bracket, &env(2)));
    account.on_trade(&print(1, 100));
    assert!(rest_buy(&mut account, 90, whole(Some(85), 110)));
    recording(account)
}

/// The working buy limit of [`long_two`].
fn buy_limit(account: &PaperAccount) -> OrderId {
    let entry = |order: &&Order| !order.is_protective();
    let mut orders = account.working_orders().iter();
    orders.find(entry).expect("it rests").id
}

fn by_strategy(account: &mut PaperAccount, command: Command) -> bool {
    let events = account.apply_strategy_command(command);
    !matches!(events.as_slice(), [VenueEvent::Rejected(_)])
}

#[test]
fn every_door_asks_once_with_its_kind_side_and_quantities() {
    use Side::{Buy, Sell};
    let entry = |_: OrderId| QuestionKind::Entry;
    let reprice = QuestionKind::Reprice;
    let order_stop = |id| QuestionKind::StopLoosened(BracketTarget::Order(id));
    let position_stop = |_: OrderId| STOP_LOOSENED;
    type Kind = fn(OrderId) -> QuestionKind;
    let cases: [(&str, Door, Kind, Side, i64); 20] = [
        (
            "a market buy",
            |account| account.market(Side::Buy, Decimal::from(100), Bracket::none(), &env(1)),
            entry,
            Buy,
            1,
        ),
        (
            "a resting limit",
            |account| rest_buy(account, 95, Bracket::none()),
            entry,
            Buy,
            1,
        ),
        (
            "a resting stop",
            |account| {
                let at = Decimal::from(105);
                account.place_resting(Side::Buy, EntryKind::Stop, at, Bracket::none(), &env(3))
            },
            entry,
            Buy,
            3,
        ),
        (
            "a named order",
            |account| {
                let intent = OrderIntent::market(Side::Buy, Decimal::TWO);
                account.try_place_intent(intent).is_ok()
            },
            entry,
            Buy,
            2,
        ),
        (
            "an opposite order past the position",
            |account| account.market(Side::Sell, Decimal::from(100), Bracket::none(), &env(3)),
            entry,
            Sell,
            3,
        ),
        (
            "a reversal",
            |account| account.try_reverse_position(Bracket::none()).is_ok(),
            entry,
            Sell,
            4,
        ),
        (
            "a strategy's market buy",
            |account| {
                let command = Command::PlaceMarket {
                    side: Side::Buy,
                    quantity: Decimal::ONE,
                    bracket: Bracket::none(),
                };
                by_strategy(account, command)
            },
            entry,
            Buy,
            1,
        ),
        (
            "a strategy's limit",
            |account| {
                let command = Command::PlaceLimit {
                    side: Side::Buy,
                    quantity: Decimal::ONE,
                    price: Decimal::from(95),
                    bracket: Bracket::none(),
                    cancel_at: None,
                    flat_only: false,
                };
                by_strategy(account, command)
            },
            entry,
            Buy,
            1,
        ),
        (
            "an opposite order that fills only while flat",
            |account| {
                let sell = OrderIntent::limit(Side::Sell, Decimal::ONE, Decimal::from(110));
                account.try_place_intent(sell.only_when_flat()).is_ok()
            },
            entry,
            Sell,
            1,
        ),
        (
            "a strategy's stop",
            |account| {
                let command = Command::PlaceStop {
                    side: Side::Buy,
                    quantity: Decimal::ONE,
                    trigger: Decimal::from(105),
                    bracket: Bracket::none(),
                };
                by_strategy(account, command)
            },
            entry,
            Buy,
            1,
        ),
        (
            "a reprice by hand",
            |account| {
                let id = buy_limit(account);
                !account.amend_order_price(id, Decimal::from(92)).is_empty()
            },
            reprice,
            Buy,
            1,
        ),
        (
            "a reprice by a strategy",
            |account| {
                let (id, price) = (buy_limit(account), Decimal::from(92));
                by_strategy(account, Command::ModifyOrder { id, price })
            },
            reprice,
            Buy,
            1,
        ),
        (
            "a resting order's stop loosened",
            |account| {
                let id = buy_limit(account);
                account.set_order_bracket(id, whole(Some(80), 110)).is_ok()
            },
            order_stop,
            Buy,
            1,
        ),
        (
            "the position's stop loosened from the card",
            |account| (account.set_position_bracket(Some(Decimal::from(90)), None)).is_ok(),
            position_stop,
            Buy,
            2,
        ),
        (
            "the position's stop dragged off",
            |account| {
                account.amend_leg(BracketTarget::Position, Leg::StopLoss, None);
                true
            },
            position_stop,
            Buy,
            2,
        ),
        (
            "the position's stop dragged farther",
            |account| {
                let stop = Some(Decimal::from(90));
                account.amend_leg(BracketTarget::Position, Leg::StopLoss, stop);
                true
            },
            position_stop,
            Buy,
            2,
        ),
        (
            "the position's stop taken off by a strategy",
            |account| {
                let command = Command::SetBracket {
                    stop_loss: None,
                    take_profit: None,
                };
                by_strategy(account, command)
            },
            position_stop,
            Buy,
            2,
        ),
        (
            "an order as big as the position beside a close on its way",
            |account| {
                let _ = account.close_position();
                account.market(Side::Sell, Decimal::from(100), Bracket::none(), &env(2))
            },
            entry,
            Sell,
            2,
        ),
        (
            "a resting order's rung dragged farther",
            |account| {
                let id = buy_limit(account);
                account.amend_rung(id, 0, Leg::StopLoss, Some(Decimal::from(80)));
                true
            },
            order_stop,
            Buy,
            1,
        ),
        (
            "a resting order's stop loosened by a strategy",
            |account| {
                let (id, bracket) = (buy_limit(account), whole(None, 110));
                by_strategy(account, Command::SetOrderBracket { id, bracket })
            },
            order_stop,
            Buy,
            1,
        ),
    ];
    for (name, door, kind, side, quantity) in cases {
        let dir = ScratchDir::new("lock-question-doors");
        let mut account = long_two(&dir, whole(Some(95), 110));
        let id = buy_limit(&account);
        assert!(door(&mut account), "{name}");
        let asked = only(&mut account, name);
        assert_eq!((asked.kind, asked.side), (kind(id), side), "{name}");
        let quantity = Decimal::from(quantity);
        assert_eq!(
            (asked.asked, asked.admitted),
            (quantity, quantity),
            "{name}"
        );
        let told_flat = asked.position == Ok(None);
        assert_eq!(told_flat, name.contains("only while flat"), "{name}");
    }
}

#[test]
fn what_opens_nothing_never_asks() {
    fn sell(account: &mut PaperAccount, quantity: i64) -> bool {
        let price = Decimal::from(100);
        account.market(Side::Sell, price, Bracket::none(), &env(quantity))
    }
    let single = whole(Some(95), 110);
    let laddered = rungs([Some(95), Some(97)]);
    let cases: [(&str, Bracket, Door); 11] = [
        ("a close", single, |account| {
            let _ = account.close_position();
            true
        }),
        ("a partial close", single, |account| {
            let quantity = Decimal::ONE;
            let events = account.dispatch(Command::ClosePartial { quantity });
            account.handle_events(events);
            true
        }),
        ("a flatten", single, |account| !account.flatten().is_empty()),
        ("a cancel", single, |account| {
            !account.cancel_order(buy_limit(account)).is_empty()
        }),
        ("a cancel of all", single, |account| {
            !account.cancel_all_orders().is_empty()
        }),
        ("a tighter stop", single, |account| {
            let tighter = account.set_position_bracket(Some(Decimal::from(97)), None);
            let id = buy_limit(account);
            tighter.is_ok() && account.set_order_bracket(id, whole(Some(87), 110)).is_ok()
        }),
        ("a first stop", Bracket::none(), |account| {
            (account.set_position_bracket(Some(Decimal::from(90)), None)).is_ok()
        }),
        ("a target edit", single, |account| {
            account.amend_leg(
                BracketTarget::Position,
                Leg::TakeProfit,
                Some(Decimal::from(120)),
            );
            true
        }),
        ("an opposite order that only reduces", single, |account| {
            sell(account, 2)
        }),
        ("the same beside a ladder", laddered, |account| {
            sell(account, 2)
        }),
        (
            "one resting, moved and its stop loosened",
            single,
            |account| {
                let (at, stop) = (
                    Decimal::from(105),
                    Bracket::whole(Some(Decimal::from(106)), None),
                );
                let placed = account.place_resting(Side::Sell, EntryKind::Limit, at, stop, &env(1));
                let id = account.working_orders().last().expect("it rests").id;
                let loose = Bracket::whole(Some(Decimal::from(109)), None);
                let moved = !account.amend_order_price(id, Decimal::from(104)).is_empty();
                placed && moved && account.set_order_bracket(id, loose).is_ok()
            },
        ),
    ];
    for (name, bracket, door) in cases {
        let dir = ScratchDir::new("lock-question-none");
        let mut account = long_two(&dir, bracket);
        assert!(door(&mut account), "{name}");
        assert_eq!(questions(&mut account), [], "{name}");
    }
}

/// Beside an order resting on its side the lock leaves a reversal nothing to
/// open, so it is sent as the close it still is.
#[test]
fn a_reversal_trimmed_to_its_close_asks_nothing() {
    let dir = ScratchDir::new("lock-question-reversal");
    let mut rules = LockRules::default();
    rules.max_size.enabled = true;
    rules.max_size.contracts = Decimal::ONE;
    let (mut account, _lock) = account_under(&dir, rules);
    assert!(account.market(Side::Buy, Decimal::from(100), Bracket::none(), &env(1)));
    account.on_trade(&print(1, 100));
    let at = Decimal::from(110);
    assert!(account.place_resting(Side::Sell, EntryKind::Limit, at, Bracket::none(), &env(1)));
    let mut account = recording(account);
    let answer = account.try_reverse_position(Bracket::none());
    assert!(answer.is_ok(), "{answer:?}");
    let toast = account.take_toast().unwrap_or_default();
    assert!(toast.contains("trimmed to 1 by the lock"), "{toast}");
    assert_eq!(questions(&mut account), []);
    account.on_trade(&print(2, 100));
    assert!(account.position_summary().is_none(), "it only closed");
}

#[test]
fn painting_never_asks() {
    let desk = crate::desk::Desk::default();
    let dir = ScratchDir::new("lock-question-painting");
    let mut account = long_two(&dir, whole(Some(95), 110));
    for _ in 0..3 {
        let aim = Decimal::from(95);
        let sent = account.entry_as_sent(Side::Buy, aim, Bracket::none(), &env(1));
        assert!(sent.is_some(), "it would go");
        let _ = account.lock_standing();
        let _ = desk.trade_bar(&account, "Shift+R");
        let _ = desk.position_actions(&account);
    }
    assert_eq!(account.take_lock_questions(), (Vec::new(), 0));
}

#[test]
fn an_order_refused_before_it_is_sent_never_asks() {
    let dir = ScratchDir::new("lock-question-refused");
    let (account, _lock) = locked_account(&dir, LockMode::Refuse);
    let mut account = recording(account);
    assert!(!rest_buy(&mut account, 85, Bracket::none()));
    assert_eq!(questions(&mut account), [], "by the trading lock");

    let mut account = long_two(&dir, Bracket::none());
    assert!(!rest_buy(&mut account, 105, Bracket::none()));
    assert_eq!(questions(&mut account), [], "through the market already");

    let hook = crate::risk_sizing::parse_hook("1:1:1:BRL").expect("it reads");
    let account = PaperAccount::with_trades_dir(dir.path().join("risk")).with_risk_hook(hook);
    let mut account = recording(account);
    account.set_symbol("LOCKX");
    account.seed(&print(0, 100));
    let far = Bracket::whole(Some(Decimal::from(90)), None);
    let intent = OrderIntent::market(Side::Buy, Decimal::ONE).with_bracket(far);
    let answer = account.try_place_intent(intent);
    assert!(matches!(answer, Err(EntryRefusal::Risk(_))), "{answer:?}");
    assert_eq!(questions(&mut account), [], "by the risk per trade");
}

#[test]
fn the_facts_are_from_before_the_order_is_sent() {
    let dir = ScratchDir::new("lock-question-before");
    let (mut account, lock) = account_under(&dir, LockRules::default());
    account.set_lock_asset("WIN");
    lock.tell(5_000, CivilDate::from_ymd(2026, 12, 3), ClockTime::hm(9, 0));
    let mut account = recording(account);
    let bracket = ladder([Some(90), Some(85)]);
    assert!(account.market(Side::Buy, Decimal::from(100), bracket, &env(2)));
    let asked = only(&mut account, "from flat");
    let price = Decimal::from(100);
    assert_eq!(asked.position, Ok(None), "known flat");
    assert_eq!(asked.working, Ok(Vec::new()));
    assert_eq!(
        asked.unanswered_entries,
        Ok(Vec::new()),
        "not its own order"
    );
    assert_eq!(asked.unanswered_others, Ok(0));
    assert_eq!((asked.price, asked.bracket), (Ok(price), bracket));
    assert_eq!((asked.mark, asked.mark_ms), (Ok(price), Ok(0)));
    assert_eq!(asked.route, Route::Sim);
    assert_eq!(
        (asked.asset, asked.symbol),
        (Ok("WIN".into()), "LOCKX".into())
    );
    assert_eq!(asked.told_ms, Ok(5_000));
    assert_eq!(asked.told_time, Ok(ClockTime::hm(9, 0)));
    let day = asked.day.expect("told");
    assert_eq!(day.session_date, "2026-12-03");
    assert_eq!(day.ledger, RouteDay::default());
    assert_eq!(day.closes, Ok(Vec::new()), "known to have none");

    account.on_trade(&print(1, 100));
    assert!(rest_buy(&mut account, 90, Bracket::none()));
    let id = buy_limit(&account);
    assert!(!account.amend_order_price(id, Decimal::from(92)).is_empty());
    let asked = questions(&mut account);
    assert_eq!(asked[0].working, Ok(Vec::new()), "not its own order");
    assert_eq!(asked[1].price, Ok(Decimal::from(92)));
    let before = asked[1].working.as_ref().expect("read");
    assert_eq!(before[0].price, Some(Decimal::from(90)), "where it stood");
    assert_eq!([asked[0].id, asked[1].id], [1, 2], "ids count up");
}

#[test]
fn a_trimmed_order_carries_what_was_asked_and_what_went() {
    let dir = ScratchDir::new("lock-question-trimmed");
    let mut rules = LockRules::default();
    rules.max_size.enabled = true;
    let (account, _lock) = account_under(&dir, rules);
    let mut account = recording(account);
    assert!(account.market(Side::Buy, Decimal::from(100), Bracket::none(), &env(3)));
    let asked = only(&mut account, "3 asked");
    let sizes = (Decimal::from(3), Decimal::TWO);
    assert_eq!((asked.asked, asked.admitted), sizes);
}

#[test]
fn a_fact_not_known_names_its_reason() {
    let dir = ScratchDir::new("lock-question-unknown");
    // No print, no asset, no trading lock.
    let account = PaperAccount::with_trades_dir(dir.path().join("bare"));
    let mut account = recording(account);
    let intent = || OrderIntent::market(Side::Buy, Decimal::ONE);
    assert!(account.try_place_intent(intent()).is_ok());
    let asked = only(&mut account, "a bare account");
    assert_eq!(asked.price, Err(Unknown::NoPrice));
    assert_eq!(asked.mark, Err(Unknown::NoPrice));
    assert_eq!(asked.mark_ms, Err(Unknown::NoPrice));
    assert_eq!(asked.asset, Err(Unknown::NoAsset));
    assert_eq!(asked.day, Err(Unknown::NoTradingLock));
    assert_eq!(asked.told_ms, Err(Unknown::NoTradingLock));

    let not_told = || Unknown::Day(DayUnknown::NotTold);
    account.set_trading_lock(LockHandle::new(TradingLock::default()));
    assert!(account.try_place_intent(intent()).is_ok());
    let asked = only(&mut account, "no date told");
    assert_eq!(asked.day, Err(not_told()));
    assert_eq!(asked.told_ms, Err(not_told()));
    assert_eq!(asked.told_time, Err(not_told()));

    type Break = fn(&mut crate::fake_broker::Script);
    let cases: [(&str, Break, Unknown, Option<Unknown>); 3] = [
        (
            "a position that does not read",
            |script| script.position_unknown = true,
            Unknown::PositionUnreadable,
            None,
        ),
        (
            "an account not read yet",
            |script| script.unread = true,
            Unknown::OnlyLastRead,
            Some(Unknown::OnlyLastRead),
        ),
        (
            "a link that is down",
            |script| script.link = Some(LinkState::Lost),
            Unknown::BrokerCannotSay,
            Some(Unknown::BrokerCannotSay),
        ),
    ];
    for (name, break_it, position, orders) in cases {
        let (account, _lock, script) = long_on(&dir, TradeMode::Demo);
        let mut account = recording(account);
        break_it(&mut script.borrow_mut());
        assert!(account.try_place_intent(intent()).is_ok(), "{name}");
        let asked = only(&mut account, name);
        assert_eq!(asked.route, Route::Demo, "{name}");
        assert_eq!(asked.position, Err(position), "{name}");
        assert_eq!(asked.working.err(), orders, "{name}");
        assert_eq!(asked.unanswered_entries.err(), orders, "{name}");
        assert_eq!(asked.unanswered_others.err(), orders, "{name}");
    }
}

/// A saved day that does not read is not a day with nothing on it.
#[test]
fn a_saved_day_that_does_not_read_is_unread_in_the_question() {
    let dir = ScratchDir::new("lock-question-unread-day");
    let rules = dir.path().join("trading-lock.toml");
    let day = dir.path().join(crate::trading_lock::store::DAY_FILE);
    std::fs::create_dir_all(&day).expect("a folder never reads as a file");
    let hosted = crate::trading_lock::store::HostedLock::open(rules, day);
    let lock = hosted.handle.clone();
    lock.tell(0, CivilDate::from_ymd(2026, 12, 3), ClockTime::hm(9, 0));
    let why = lock.report().day_unread.expect("it does not read");
    let mut account = PaperAccount::with_trades_dir(dir.path().join("paper"));
    account.set_trading_lock(lock);
    account.seed(&print(0, 100));
    let mut account = recording(account);
    assert!(account.market(Side::Buy, Decimal::from(100), Bracket::none(), &env(1)));
    let asked = only(&mut account, "an unread day");
    assert_eq!(asked.day, Err(Unknown::Day(DayUnknown::Unread(why))));
    assert_eq!(asked.told_ms, Ok(0));
}

/// A list of closes that may lack one is not known, never a shorter list; what
/// the day adds up to stays known.
#[test]
fn closes_that_may_be_missing_are_not_a_short_list() {
    use crate::kept_day::RouteAsset;
    let at = |asset: &'static str| RouteAsset {
        route: Route::Sim,
        asset,
    };
    let lost = |lock: &LockHandle, asset| {
        let (one, price) = (Decimal::ONE, Decimal::from(100));
        let trade = ClosedTrade::new(Side::Buy, one, price, price - one, 1, 2);
        lock.record_close(at(asset), &trade);
    };
    let dir = ScratchDir::new("lock-question-closes");
    let paths = ["trading-lock.toml", crate::trading_lock::store::DAY_FILE];
    let [rules, day] = paths.map(|name| dir.path().join(name));
    let open = || {
        let hosted = crate::trading_lock::store::HostedLock::open(rules.clone(), day.clone());
        let date = CivilDate::from_ymd(2026, 12, 3);
        hosted.handle.tell(0, date, ClockTime::hm(9, 0));
        hosted
    };
    let closes = |lock: &LockHandle| lock.asset_day(at("WIN")).expect("told").closes;
    let count = |lock: &LockHandle| closes(lock).map(|closes| closes.len());

    let hosted = open();
    lost(&hosted.handle, "WIN");
    hosted.save();
    assert_eq!(count(&open().handle), Ok(1), "both files read");
    let saved = std::fs::read(&day).expect("saved");
    let record = dir.path().join(crate::trading_lock::store::RECORD_FILE);
    let recorded = std::fs::read(&record).expect("saved");
    for lost in ["gone", "damaged"] {
        std::fs::write(&record, &recorded).expect("put back");
        match lost {
            "gone" => std::fs::remove_file(&day).expect("it was there"),
            _ => std::fs::write(&day, "half a fi").expect("written over"),
        }
        let hosted = open();
        let missing = Err(DayUnknown::ClosesMissing);
        assert_eq!(
            count(&hosted.handle),
            missing,
            "an older build may have added to it: {lost}"
        );
        if let Some(retry) = hosted.day_to_read() {
            hosted.join_day(retry.read());
        }
        hosted.save();
        let again = open();
        assert!(!again.handle.files_fault(), "both read again: {lost}");
        assert_eq!(
            count(&again.handle),
            missing,
            "still, after a restart: {lost}"
        );
        let other = again.handle.asset_day(at("BTC")).expect("told");
        assert_eq!(other.closes, Err(DayUnknown::ClosesMissing), "{lost}");
    }
    std::fs::write(&day, saved).expect("put back");
    std::fs::remove_file(record).expect("saved");
    assert_eq!(
        count(&open().handle),
        Err(DayUnknown::ClosesMissing),
        "an older build's day"
    );

    let hosted = LockHandle::new(TradingLock::default());
    hosted.tell(0, CivilDate::from_ymd(2026, 12, 3), ClockTime::hm(9, 0));
    lost(&hosted, "BTC");
    assert_eq!(count(&hosted), Ok(0), "another asset's is not missing here");
    lost(&hosted, "");
    assert_eq!(count(&hosted), Err(DayUnknown::ClosesUnnamed));
    let day = hosted.asset_day(at("WIN")).expect("told");
    assert_eq!(day.ledger, RouteDay::default(), "the day stays known");
}

#[test]
fn a_ladders_stops_are_the_positions_and_never_entries() {
    let dir = ScratchDir::new("lock-question-ladder");
    let mut account = long_two(&dir, rungs([Some(95), Some(97)]));
    assert!(rest_buy(&mut account, 80, Bracket::none()));
    let asked = only(&mut account, "beside a ladder");
    let held = asked.position.expect("read").expect("long");
    let stops: Vec<_> = (held.protection.iter())
        .filter(|leg| leg.role == OrderRole::StopLoss)
        .map(|leg| leg.price)
        .collect();
    assert_eq!(stops, [Some(Decimal::from(95)), Some(Decimal::from(97))]);
    let working = asked.working.expect("read");
    assert_eq!(working.len(), 1, "the buy limit alone: {working:?}");
    assert_eq!(working[0].price, Some(Decimal::from(90)));
}

/// A ladder's own stops are working orders the chart drags by their price:
/// one moved away asks as the position's stop does, any other move never.
#[test]
fn a_ladders_own_stop_asks_only_when_it_moves_away() {
    let cases = [
        ("a stop moved away", OrderRole::StopLoss, 60, true),
        ("a stop tightened", OrderRole::StopLoss, 99, false),
        ("a target moved", OrderRole::TakeProfit, 125, false),
    ];
    for (name, role, to, asks) in cases {
        let dir = ScratchDir::new("lock-question-rung");
        let mut account = long_two(&dir, rungs([Some(95), Some(97)]));
        // Beside it a sell resting for the whole position.
        let (at, price) = (Decimal::from(130), Decimal::from(to));
        assert!(account.place_resting(Side::Sell, EntryKind::Limit, at, Bracket::none(), &env(2)));
        let mut orders = account.working_orders().iter();
        let id = orders.find(|order| order.role == role).expect("a rung").id;
        assert!(!account.amend_order_price(id, price).is_empty(), "{name}");
        let asked = questions(&mut account);
        assert_eq!(asked.len(), usize::from(asks), "{name}: {asked:?}");
        for asked in asked {
            let stop = QuestionKind::StopLoosened(BracketTarget::Order(id));
            assert_eq!((asked.kind, asked.side), (stop, Side::Buy), "{name}");
            assert_eq!(asked.asked, Decimal::ONE, "the rung's own size");
            let part = asked.bracket.parts().next().expect("the rung");
            assert_eq!(part.stop_loss, Some(price), "{name}");
            let held = asked.position.expect("read").expect("long");
            let stood = held.protection.iter().find(|leg| leg.id == id);
            let stood = stood.and_then(|leg| leg.price);
            assert_eq!(stood, Some(Decimal::from(95)), "{name}");
        }
    }
}

#[test]
fn a_chart_standing_by_sends_no_entry_and_asks_nothing() {
    let dir = ScratchDir::new("lock-question-standby");
    let mut account = long_two(&dir, Bracket::none());
    account.stand_by(Some("another chart has the broker"));
    let _ = account.market(Side::Buy, Decimal::from(100), Bracket::none(), &env(1));
    assert_eq!(questions(&mut account), []);
}

/// Last read long, the position may be gone: a sell that would only reduce
/// it may open one.
#[test]
fn an_opposite_order_asks_while_the_position_is_only_last_read() {
    let dir = ScratchDir::new("lock-question-old-position");
    for (unread, asks) in [(false, 0), (true, 1)] {
        let (account, _lock, script) = long_on(&dir, TradeMode::Demo);
        let mut account = recording(account);
        script.borrow_mut().unread = unread;
        let sell = OrderIntent::market(Side::Sell, Decimal::ONE);
        assert!(account.try_place_intent(sell).is_ok());
        assert_eq!(questions(&mut account).len(), asks, "unread: {unread}");
    }
}

/// At a broker an entry rests before the broker answers it.
#[test]
fn a_resting_entry_without_a_ticket_is_unanswered() {
    let dir = ScratchDir::new("lock-question-ticket");
    let (account, _lock, script) = long_on(&dir, TradeMode::Demo);
    let mut account = recording(account);
    let rest = |account: &mut PaperAccount| {
        account.place_resting(
            Side::Buy,
            EntryKind::Limit,
            Decimal::from(9_900),
            Bracket::none(),
            &env(1),
        )
    };
    // Room for more than one contract is the lock's matter, not this one's.
    account.set_trading_lock(LockHandle::new(TradingLock::default()));
    for ticket in [None, Some(7)] {
        assert!(rest(&mut account));
        let _ = questions(&mut account);
        let id = account.working_orders()[0].id;
        script
            .borrow_mut()
            .tickets
            .extend(ticket.map(|ticket| (id, ticket)));
        assert!(rest(&mut account));
        let asked = only(&mut account, "the next one");
        let listed = |orders: Result<Vec<Order>, Unknown>| {
            orders.expect("read").iter().any(|order| order.id == id)
        };
        assert_eq!(listed(asked.working), ticket.is_some(), "{ticket:?}");
        assert_eq!(
            listed(asked.unanswered_entries),
            ticket.is_none(),
            "{ticket:?}"
        );
        assert_eq!(asked.unanswered_others, Ok(0), "{ticket:?}");
    }
}

#[test]
fn an_unanswered_entry_is_listed_and_a_close_only_counted() {
    let dir = ScratchDir::new("lock-question-unanswered");
    let mut account = long_two(&dir, Bracket::none());
    let bracket = whole(Some(95), 110);
    assert!(account.market(Side::Buy, Decimal::from(100), bracket, &env(3)));
    let _ = account.close_position();
    assert!(rest_buy(&mut account, 80, Bracket::none()));
    let asked = questions(&mut account).pop().expect("the last");
    let entries = asked.unanswered_entries.expect("read");
    assert_eq!(entries.len(), 1);
    let on_its_way = (entries[0].quantity, entries[0].bracket);
    assert_eq!(on_its_way, (Decimal::from(3), bracket));
    assert_eq!(asked.unanswered_others, Ok(1));
}

/// An order whose answer was lost may be live and is on no list; the position
/// still reads.
#[test]
fn an_order_in_doubt_makes_the_orders_unknown() {
    use quantick_trading::reconcile::{Mismatch, MismatchKind};
    let dir = ScratchDir::new("lock-question-doubt");
    let (account, _lock, script) = long_on(&dir, TradeMode::Demo);
    let mut account = recording(account);
    let stop = |price| Some(Decimal::from(price));
    assert!(account.set_position_bracket(stop(9_990), None).is_ok());
    let doubted = Mismatch {
        symbol: "LOCKX".to_owned(),
        ticket: None,
        kind: MismatchKind::OrderInDoubt {
            tag: "q7".to_owned(),
            price: None,
            side: Side::Sell,
            volume: Decimal::from(3),
        },
    };
    script
        .borrow_mut()
        .reconcile
        .mismatches
        .push(doubted.clone());
    assert!(account.set_position_bracket(stop(9_980), None).is_ok());
    let asked = only(&mut account, "in doubt");
    let doubt = || Some(Unknown::OrderInDoubt);
    assert_eq!(asked.working.err(), doubt());
    assert_eq!(asked.unanswered_entries.err(), doubt());
    assert_eq!(asked.unanswered_others.err(), doubt());
    assert!(asked.position.expect("read").is_some());

    // A resting sell of what is held may open once the one in doubt filled.
    let (at, to) = (Decimal::from(10_050), Decimal::from(10_040));
    script.borrow_mut().reconcile.mismatches.clear();
    assert!(account.place_resting(Side::Sell, EntryKind::Limit, at, Bracket::none(), &env(1)));
    let id = account.working_orders()[0].id;
    assert!(!account.amend_order_price(id, to).is_empty());
    assert_eq!(questions(&mut account), [], "it only reduces");
    script.borrow_mut().reconcile.mismatches.push(doubted);
    assert!(!account.amend_order_price(id, at).is_empty());
    assert_eq!(
        only(&mut account, "a reprice").kind,
        QuestionKind::Reprice(id)
    );
}

/// A laddered add replaces the ladder before it; taking the one held off asks.
#[test]
fn a_replaced_ladder_taken_off_asks() {
    let dir = ScratchDir::new("lock-question-stacked");
    let (mut account, _lock) = account_under(&dir, LockRules::default());
    let three = |stops: [i64; 3]| {
        let part = |stop| quantick_trading::ExitPart {
            quantity: Some(Decimal::ONE),
            stop_loss: Some(Decimal::from(stop)),
            take_profit: None,
        };
        Bracket::ladder(&stops.map(part)).expect("three parts")
    };
    let (at, limit) = (Decimal::from(99), EntryKind::Limit);
    assert!(account.market(Side::Buy, Decimal::from(100), three([95, 94, 93]), &env(3)));
    assert!(account.place_resting(Side::Buy, limit, at, three([92, 91, 90]), &env(3)));
    account.on_trade(&print(1, 98));
    let mut account = recording(account);
    assert!(account.set_position_bracket(None, None).is_ok());
    let asked = only(&mut account, "its stops taken off");
    assert_eq!(asked.kind, STOP_LOOSENED);
    let held = asked.position.expect("read").expect("long");
    assert_eq!(held.protection.len(), 3);
}

/// Numbers no market has are the venue's to answer, recording or not.
#[test]
fn numbers_at_the_edge_of_the_type_never_panic() {
    for on in [false, true] {
        let dir = ScratchDir::new("lock-question-edge");
        let mut account = PaperAccount::with_trades_dir(dir.path().join("paper"));
        account.record_lock_questions(on);
        account.seed(&print(0, 100));
        let bracket = rungs([Some(90), Some(85)]);
        let intent = OrderIntent::market(Side::Buy, Decimal::TWO).with_bracket(bracket);
        assert!(account.try_place_intent(intent).is_ok());
        account.on_trade(&print(1, 100));
        let mut orders = account.working_orders().iter();
        let id = orders
            .find(|order| order.role == OrderRole::StopLoss)
            .expect("a rung")
            .id;
        for price in [Decimal::MIN, Decimal::MAX] {
            let _ = account.amend_order_price(id, price);
            let stop_loss = Some(price);
            let command = Command::SetBracket {
                stop_loss,
                take_profit: None,
            };
            let _ = account.apply_strategy_command(command);
        }
        for price in [90, 89, 88] {
            let mut intent = OrderIntent::market(Side::Buy, Decimal::MAX);
            (intent.kind, intent.price) = (EntryKind::Limit, Some(Decimal::from(price)));
            assert!(account.try_place_intent(intent).is_ok());
        }
    }
}

#[test]
fn the_queue_keeps_the_newest_and_counts_what_it_dropped() {
    let dir = ScratchDir::new("lock-question-bound");
    let mut account = long_two(&dir, Bracket::none());
    let one_more = |account: &mut PaperAccount| {
        assert!(rest_buy(account, 80, Bracket::none()));
    };
    for _ in 0..=MAX_LOCK_QUESTIONS {
        one_more(&mut account);
    }
    let (kept, dropped) = account.take_lock_questions();
    assert_eq!((kept.len(), dropped), (64, 1));
    assert_eq!((kept[0].id, kept[63].id), (1, 64), "the oldest went");

    one_more(&mut account);
    account.record_lock_questions(false);
    assert_eq!(account.take_lock_questions(), (Vec::new(), 0), "forgotten");
    one_more(&mut account);
    account.record_lock_questions(true);
    assert_eq!(questions(&mut account), [], "nothing is asked while off");
}

/// One thing done to the account, prices around 100.
#[derive(Debug, Clone, Copy)]
enum Step {
    Market(bool, i64, Bracket),
    Rest(bool, EntryKind, i64, i64, Bracket),
    Named(bool, i64, Option<i64>, Bracket),
    Strategy(bool, i64, Bracket),
    StrategyStop(Option<i64>),
    Reverse(Bracket),
    Reprice(usize, i64),
    OrderStop(usize, Bracket),
    PositionStop(Option<i64>),
    Drag(Option<i64>),
    Cancel(usize),
    CloseSome(i64),
    Close,
    Flatten,
    Print(i64),
}

fn a_bracket() -> impl Strategy<Value = Bracket> {
    let stop = || prop::option::of(80_i64..=120);
    prop_oneof![
        (stop(), stop()).prop_map(|(stop, target)| {
            Bracket::whole(stop.map(Decimal::from), target.map(Decimal::from))
        }),
        (stop(), stop()).prop_map(|(first, second)| rungs([first, second])),
    ]
}

fn a_step() -> impl Strategy<Value = Step> {
    let (side, size, at) = (any::<bool>, || 1_i64..=5, || 85_i64..=115);
    let kind = prop_oneof![Just(EntryKind::Limit), Just(EntryKind::Stop)];
    prop_oneof![
        3 => (side(), size(), a_bracket()).prop_map(|(buy, size, b)| Step::Market(buy, size, b)),
        2 => (side(), kind, at(), size(), a_bracket())
            .prop_map(|(buy, kind, at, size, b)| Step::Rest(buy, kind, at, size, b)),
        2 => (side(), size(), prop::option::of(at()), a_bracket())
            .prop_map(|(buy, size, at, b)| Step::Named(buy, size, at, b)),
        1 => (side(), size(), a_bracket()).prop_map(|(buy, size, b)| Step::Strategy(buy, size, b)),
        1 => prop::option::of(80_i64..=120).prop_map(Step::StrategyStop),
        2 => a_bracket().prop_map(Step::Reverse),
        2 => (0_usize..6, at()).prop_map(|(which, at)| Step::Reprice(which, at)),
        2 => (0_usize..6, a_bracket()).prop_map(|(which, b)| Step::OrderStop(which, b)),
        2 => prop::option::of(80_i64..=120).prop_map(Step::PositionStop),
        1 => prop::option::of(80_i64..=120).prop_map(Step::Drag),
        1 => (0_usize..6).prop_map(Step::Cancel),
        1 => size().prop_map(Step::CloseSome),
        1 => Just(Step::Close),
        1 => Just(Step::Flatten),
        6 => at().prop_map(Step::Print),
    ]
}

/// Do `step`, and what the caller was answered, written out.
fn take(account: &mut PaperAccount, step: Step, count: u64) -> String {
    let side = |buy| if buy { Side::Buy } else { Side::Sell };
    let price = Decimal::from;
    let order = |account: &PaperAccount, which: usize| {
        let orders = account.working_orders();
        // One long gone is as good a target as one working.
        orders.get(which).map_or(OrderId(9_999), |order| order.id)
    };
    match step {
        Step::Market(buy, size, bracket) => {
            let mark = account.mark_price().unwrap_or_default();
            let events = account.market_events(side(buy), mark, bracket, &env(size));
            format!("{events:?}")
        }
        Step::Rest(buy, kind, at, size, bracket) => {
            let rests = account.place_resting(side(buy), kind, price(at), bracket, &env(size));
            rests.to_string()
        }
        Step::Named(buy, size, at, bracket) => {
            let mut intent = OrderIntent::market(side(buy), price(size)).with_bracket(bracket);
            if let Some(at) = at {
                (intent.kind, intent.price) = (EntryKind::Limit, Some(price(at)));
            }
            format!("{:?}", account.try_place_intent(intent))
        }
        Step::Strategy(buy, size, bracket) => {
            let (side, quantity) = (side(buy), price(size));
            let command = Command::PlaceMarket {
                side,
                quantity,
                bracket,
            };
            format!("{:?}", account.apply_strategy_command(command))
        }
        Step::StrategyStop(stop) => {
            let command = Command::SetBracket {
                stop_loss: stop.map(price),
                take_profit: None,
            };
            format!("{:?}", account.apply_strategy_command(command))
        }
        Step::Reverse(bracket) => format!("{:?}", account.try_reverse_position(bracket)),
        Step::Reprice(which, at) => {
            let id = order(account, which);
            format!("{:?}", account.amend_order_price(id, price(at)))
        }
        Step::OrderStop(which, bracket) => {
            let id = order(account, which);
            format!("{:?}", account.set_order_bracket(id, bracket))
        }
        Step::PositionStop(stop) => {
            format!("{:?}", account.set_position_bracket(stop.map(price), None))
        }
        Step::Drag(stop) => {
            account.amend_leg(BracketTarget::Position, Leg::StopLoss, stop.map(price));
            String::new()
        }
        Step::Cancel(which) => {
            let id = order(account, which);
            format!("{:?}", account.cancel_order(id))
        }
        Step::CloseSome(size) => {
            let quantity = price(size);
            let events = account.dispatch(Command::ClosePartial { quantity });
            account.handle_events(events.clone());
            format!("{events:?}")
        }
        Step::Close => format!("{:?}", account.close_position()),
        Step::Flatten => format!("{:?}", account.flatten()),
        Step::Print(at) => {
            account.on_trade(&print(count, at));
            String::new()
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(96))]

    /// Recording changes nothing: the same steps on two accounts, one
    /// recording, give the same answers, venue events, position, orders,
    /// closed trades, toasts and lock day, on the simulator and at a broker,
    /// whether the lock refuses or only warns.
    #[test]
    fn recording_changes_no_order(
        steps in prop::collection::vec(a_step(), 1..40),
        warns in any::<bool>(),
        at_broker in any::<bool>(),
    ) {
        let dir = ScratchDir::new("lock-question-same");
        let mode = if warns { LockMode::Warn } else { LockMode::Refuse };
        let start = |name: &str, on: bool| {
            let mut rules = LockRules { mode, ..LockRules::default() };
            rules.max_size.enabled = true;
            rules.max_size.contracts = Decimal::from(4);
            rules.stop.enabled = warns;
            rules.stop.max_points_per_contract = Decimal::from(12);
            rules.daily_loss.enabled = true;
            rules.daily_loss.limit_points = Decimal::from(60);
            rules.daily_loss.contract_margin_points = Decimal::ONE;
            rules.daily_loss.final_contract_points = Decimal::ONE;
            let lock = LockHandle::new(TradingLock::new(rules, None));
            lock.tell(0, CivilDate::from_ymd(2026, 12, 3), ClockTime::hm(9, 0));
            let mut account = PaperAccount::with_trades_dir(dir.path().join(name).join("paper"));
            account.set_symbol("LOCKX");
            account.set_trading_lock(lock.clone());
            if at_broker {
                account.attach_broker(crate::fake_broker::broker(TradeMode::Demo).0);
            }
            account.seed(&print(0, 100));
            account.set_bot_listening(true);
            account.record_lock_questions(on);
            (account, lock)
        };
        let (mut plain, plain_lock) = start("plain", false);
        let (mut recorded, recorded_lock) = start("recorded", true);
        let mut before = 0;
        for (count, step) in (1_u64..).zip(steps) {
            let mut resting: Vec<_> =
                recorded.venue().working_orders().iter().map(|order| order.id).collect();
            recorded.venue().in_flight_entries(&mut resting);
            let answer = take(&mut plain, step, count);
            prop_assert_eq!(&answer, &take(&mut recorded, step, count), "{:?}", step);
            prop_assert_eq!(plain.drain_bot_events(), recorded.drain_bot_events());
            let (left, right) = (plain.venue(), recorded.venue());
            prop_assert_eq!(left.position(), right.position());
            prop_assert_eq!(left.working_orders(), right.working_orders());
            prop_assert_eq!(left.in_flight(), right.in_flight());
            prop_assert_eq!(left.closed_trades(), right.closed_trades());
            prop_assert_eq!(plain.take_notice(), recorded.take_notice());
            prop_assert_eq!(plain_lock.report(), recorded_lock.report());
            prop_assert_eq!(plain.take_lock_questions(), (Vec::new(), 0));

            let (asked, dropped) = recorded.take_lock_questions();
            // One print may leave every order resting with nothing to reduce.
            let most = if matches!(step, Step::Print(_)) { resting.len().max(1) } else { 1 };
            prop_assert!(asked.len() <= most && dropped == 0, "{:?}: {:?}", step, asked);
            for question in asked {
                prop_assert_eq!(question.id, before, "ids count up");
                before += 1;
            }
        }
    }
}

/// An unusable exit plan refuses a reversal that would open, in its own words;
/// one the lock trims to a plain close still goes.
#[test]
fn an_unusable_exit_plan_holds_a_reversal_unless_it_only_closes() {
    for closes in [false, true] {
        let dir = ScratchDir::new("lock-question-reversal-plan");
        let mut rules = LockRules::default();
        rules.max_size.enabled = true;
        // Room for the whole reversal, so it opens unless an order rests beside it.
        rules.max_size.contracts = Decimal::TWO;
        let (mut account, _lock) = account_under(&dir, rules);
        assert!(account.market(Side::Buy, Decimal::from(100), Bracket::none(), &env(1)));
        account.on_trade(&print(1, 100));
        if closes {
            // Resting beside it, this leaves the reversal nothing to open.
            let (kind, at) = (EntryKind::Limit, Decimal::from(110));
            assert!(account.place_resting(Side::Sell, kind, at, Bracket::none(), &env(1)));
        }
        account.add_order_strategy(crate::order_strategies::OrderStrategy {
            name: "Partial".to_owned(),
            rows: vec![crate::order_strategies::StrategyRow {
                share_percent: Decimal::from(80),
                gain_ticks: Some(2),
                loss_ticks: Some(2),
                gain_points: None,
                loss_points: None,
            }],
        });
        account.choose_exit(crate::account::ExitChoice::Plan(0));
        let answer = account.try_reverse_position(Bracket::none());
        account.on_trade(&print(2, 100));
        if closes {
            assert!(answer.is_ok(), "{answer:?}");
            assert!(account.position_summary().is_none(), "it only closed");
        } else {
            let said = match &answer {
                Err(crate::account::EntryRefusal::Plan(said)) => said.as_str(),
                _ => "",
            };
            assert!(said.contains("close 80%"), "{answer:?}");
            assert!(account.position_summary().is_some(), "still long");
        }
    }
}
