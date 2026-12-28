//! Throwaway: who says a refusal, how often, and for which market.

use quantick_trading::EntryKind;

use super::*;

/// What stands on the strip, and the toast waiting.
fn heard(
    paper: &mut TabPaper,
    now: Instant,
    shown: bool,
) -> (Option<(String, u32)>, Option<String>) {
    paper.settle_lock_words(now, NOON, shown);
    let strip = paper.lock_notices().message();
    let strip = strip.map(|said| (said.message.text.clone(), said.times));
    (strip, paper.take_toast())
}

fn market() -> TradeCommand {
    TradeCommand::Market { side: Side::Buy }
}

/// Long 1 at 100 stopped at 90, a buy limit at 80 stopped at 70, and only then a
/// lock that says `says`.
fn holding(desk: &mut Desk, says: Value) -> TabPaper {
    let mut paper = desk.chart(SessionSource::Live);
    let account = paper.account_mut();
    let stop = |at: i64| Bracket::whole(Some(at.into()), None);
    let one = OrderIntent::market(Side::Buy, Decimal::ONE).with_bracket(stop(90));
    account.try_place_intent(one).expect("nothing counts yet");
    account.on_trade(&print(1));
    let rests = OrderIntent::limit(Side::Buy, Decimal::ONE, 80.into()).with_bracket(stop(70));
    account.try_place_intent(rests).expect("it rests");
    desk.count("A", says);
    let _ = heard(&mut paper, Instant::now(), true);
    paper
}

#[test]
fn each_door_says_a_refusal_once_on_the_strip_and_never_as_a_toast() {
    let mut desk = Desk::new();
    let mut paper = holding(&mut desk, json!(["refuse", "no"]));
    let id = (paper.account().working_orders().iter())
        .find(|order| !order.is_protective())
        .expect("it rests")
        .id;
    let limit = OrderIntent::limit(Side::Buy, Decimal::ONE, 85.into());
    assert!(matches!(limit.kind, EntryKind::Limit));
    let doors = [
        market(),
        TradeCommand::Place {
            intent: Box::new(OrderIntent::market(Side::Buy, Decimal::ONE)),
        },
        TradeCommand::Place {
            intent: Box::new(limit),
        },
        TradeCommand::Reverse,
        TradeCommand::SetBracket {
            stop_loss: Some(80.into()),
            take_profit: None,
        },
        TradeCommand::Amend {
            id,
            bracket: Box::new(Bracket::whole(Some(60.into()), None)),
        },
    ];
    let now = Instant::now();
    for (at, door) in (1..).zip(doors) {
        let name = format!("{door:?}");
        let answer = paper.execute(door);
        assert!(
            matches!(answer.refusal, Some(TradeRefusal::Locked(_))),
            "{name}: {answer:?}"
        );
        let (strip, toast) = heard(&mut paper, now, true);
        assert_eq!(strip, Some(("A: no".to_owned(), at)), "{name}");
        assert_eq!(toast, None, "{name}");
    }
}

#[test]
fn a_closing_press_is_said_nothing_of() {
    let mut desk = Desk::new();
    let mut paper = holding(&mut desk, json!(["refuse", "no"]));
    let _ = paper.execute(TradeCommand::Close);
    let _ = paper.execute(TradeCommand::Flatten);
    paper.account_mut().on_trade(&print(2));
    let (strip, toast) = heard(&mut paper, Instant::now(), true);
    assert_eq!(strip, None);
    assert!(toast.is_some(), "the fill's own words");
}

#[test]
fn a_word_of_the_market_left_is_not_said_of_the_next_one() {
    let mut desk = Desk::new();
    desk.count("A", json!(["refuse", "no"]));
    let mut paper = desk.chart(SessionSource::Live);
    let _ = heard(&mut paper, Instant::now(), true);
    let _ = paper.execute(market());
    paper.set_symbol("OTHERX");
    let (strip, toast) = heard(&mut paper, Instant::now(), true);
    assert_eq!((strip, toast), (None, None), "the order was LOCKX's");
}

#[test]
fn a_word_of_the_day_left_is_not_said_on_the_next_one() {
    let mut desk = Desk::new();
    desk.count("A", json!(["refuse", "no"]));
    let mut paper = desk.chart(SessionSource::Live);
    let _ = heard(&mut paper, Instant::now(), true);
    let _ = paper.execute(market());
    let account = paper.account_mut();
    account.set_session_source(SessionSource::Replay);
    let (strip, toast) = heard(&mut paper, Instant::now(), true);
    assert_eq!((strip, toast), (None, None), "the order was the live day's");
}

#[test]
fn a_recording_says_it_and_another_one_forgets_it() {
    let mut desk = Desk::new();
    desk.count("A", json!(["refuse", "no"]));
    let mut paper = desk.chart(SessionSource::Replay);
    let now = Instant::now();
    let _ = heard(&mut paper, now, true);
    let _ = paper.execute(market());
    assert_eq!(
        heard(&mut paper, now, true).0,
        Some(("A: no".to_owned(), 1))
    );
    paper
        .account_mut()
        .set_session_source(SessionSource::Replay);
    assert_eq!(heard(&mut paper, now, true).0, None);
}

#[test]
fn a_chart_put_away_and_brought_back_says_it_only_while_its_eight_seconds_run() {
    let mut desk = Desk::new();
    desk.count("A", json!(["refuse", "no"]));
    let mut paper = desk.chart(SessionSource::Live);
    let start = Instant::now();
    let at = |seconds| start + Duration::from_secs(seconds);
    let _ = heard(&mut paper, start, true);
    let _ = paper.execute(market());
    assert!(heard(&mut paper, at(0), true).0.is_some());
    assert_eq!(heard(&mut paper, at(3), false).1, None, "no toast after it");
    assert!(heard(&mut paper, at(5), true).0.is_some());
    assert_eq!(heard(&mut paper, at(9), true), (None, None));
    // Refused while away: the toast only, not again on return.
    let _ = paper.execute(market());
    let _ = paper.execute(market());
    let (_, toast) = heard(&mut paper, at(10), false);
    assert_eq!(toast.as_deref(), Some("SIM: A: no"));
    assert_eq!(heard(&mut paper, at(11), true), (None, None));
}

#[test]
fn a_script_that_warns_leaves_the_fill_its_toast() {
    let mut desk = Desk::new();
    desk.count("A", json!(["warn", "careful"]));
    let mut paper = desk.chart(SessionSource::Live);
    let _ = heard(&mut paper, Instant::now(), true);
    let _ = paper.execute(market());
    paper.account_mut().on_trade(&print(1));
    let (strip, toast) = heard(&mut paper, Instant::now(), true);
    assert_eq!(strip, Some(("A: careful".to_owned(), 1)));
    let toast = toast.expect("the fill's words");
    assert!(
        toast.contains("fill") && !toast.contains("careful"),
        "{toast}"
    );
}

/// What one press for an entry with no stop came to under `rules` and a script
/// that says `says`: whether it was refused, the strip and the toast.
type Came = (bool, Option<(String, u32)>, Option<String>);

fn press(rules: &LockRules, says: Option<Value>) -> Came {
    let mut desk = Desk::under(rules.clone());
    if let Some(says) = says {
        desk.count("A", says);
    }
    let mut paper = desk.chart(SessionSource::Live);
    let _ = heard(&mut paper, Instant::now(), true);
    let refused = paper.execute(market()).refusal.is_some();
    let (strip, toast) = heard(&mut paper, Instant::now(), true);
    (refused, strip, toast)
}

#[test]
fn both_locks_speaking_of_one_press_is_one_message() {
    for mode in [LockMode::Refuse, LockMode::Warn] {
        let mut rules = LockRules::default();
        rules.stop.enabled = true;
        rules.stop.max_points_per_contract = Decimal::TEN;
        rules.mode = mode;
        let alone = press(&rules, None);
        assert!(alone.1.is_none(), "{mode:?}: {alone:?}");
        assert!(alone.2.is_some(), "{mode:?}: it says its own: {alone:?}");
        assert_eq!(press(&rules, Some(json!(["nothing"]))), alone, "{mode:?}");
        for says in [json!(["refuse", "no"]), json!(["warn", "careful"])] {
            let came = press(&rules, Some(says.clone()));
            let messages = usize::from(came.1.is_some()) + usize::from(came.2.is_some());
            assert_eq!(messages, 1, "{mode:?} and {says}: {came:?}");
            if alone.0 {
                assert_eq!(came, alone, "the trading lock refuses first");
            }
        }
    }
}

#[test]
fn between_two_recordings_of_one_market_the_word_is_gone_and_the_next_is_said() {
    let mut desk = Desk::new();
    desk.count("A", json!(["refuse", "no"]));
    let mut paper = desk.chart(SessionSource::Replay);
    for shown in [true, false] {
        let _ = heard(&mut paper, Instant::now(), shown);
        let _ = paper.execute(market());
        let account = paper.account_mut();
        account.set_session_source(SessionSource::Replay);
        assert_eq!(heard(&mut paper, Instant::now(), shown), (None, None));
        paper.account_mut().on_trade(&print(0));
        paper.tell_locks(&prints(0));
        let answer = paper.execute(market());
        assert!(answer.refusal.is_some(), "the new one is asked too");
        let (strip, toast) = heard(&mut paper, Instant::now(), shown);
        assert_eq!((strip.is_some(), toast.is_some()), (shown, !shown));
    }
}

#[test]
fn staying_on_the_same_market_and_feed_loses_no_word() {
    let mut desk = Desk::new();
    desk.count("A", json!(["refuse", "no"]));
    let mut paper = desk.chart(SessionSource::Live);
    let _ = heard(&mut paper, Instant::now(), true);
    let _ = paper.execute(market());
    let _ = paper.set_symbol("LOCKX");
    paper.account_mut().set_session_source(SessionSource::Live);
    let (strip, _) = heard(&mut paper, Instant::now(), true);
    assert_eq!(strip, Some(("A: no".to_owned(), 1)), "a reconnect");
}
