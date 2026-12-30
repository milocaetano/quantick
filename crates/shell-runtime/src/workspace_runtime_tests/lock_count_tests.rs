//! Counting locks on the real script engine, from the list to the order: what
//! each answer does on the simulator, sixteen of them, one that is stuck, and
//! that a broker's orders and every close go as without any.

use std::path::Path;
use std::sync::{PoisonError, RwLock, RwLockReadGuard};

use quantick_engine::Side;
use quantick_paper::PaperAccount;
use quantick_paper::account::EntryRefusal;
use quantick_paper::fake_broker::TradeMode;
use quantick_paper::plugin_api::notices::Level;
use quantick_session::lock_watch::counting::Outcome;
use quantick_trading::{Bracket, OrderIntent};
use rust_decimal::Decimal;

use super::lock_watch_tests::{CLOSE, LOCKS, account, arm, live, session};
use super::*;

const NOTHING: &str = r#"lock("Nothing", {}, () => {});"#;
const WARNS: &str = r#"lock("Warns", {}, () => ({ warn: "careful" }));"#;
const TO_TWO: &str = r#"lock("Two", {}, () => ({ trim: 2, reason: "enough" }));"#;
const TO_ONE: &str = r#"lock("One", {}, () => ({ trim: 1, reason: "less" }));"#;
const REFUSES: &str = r#"lock("Refuses", {}, () => ({ refuse: "not now" }));"#;
/// A step no budget stops: its thread stays busy a while.
const STUCK: &str = r#"lock("Stuck", {}, () => {
  const big = Array(1 << 16).fill("ab");
  for (;;) big.join(",");
});"#;

/// Four stuck texts refuse every load in the process: the test that leaves
/// them runs beside none that wants a healthy answer.
static STUCK_ALONE: RwLock<()> = RwLock::new(());

/// Held by a test that wants healthy answers.
pub(super) fn healthy() -> RwLockReadGuard<'static, ()> {
    STUCK_ALONE.read().unwrap_or_else(PoisonError::into_inner)
}

/// `desk` with each of `texts` counting. `clock` times their answers.
fn counting(clock: fn() -> Instant, texts: &[&str]) -> Desk {
    let mut desk = Desk::new();
    let file = desk.dir.join(quantick_stores::watched_locks::FILE);
    timed_by(&mut desk, clock, &file);
    live(&mut desk, 1..=4);
    for (at, text) in texts.iter().enumerate() {
        count(&mut desk, &format!("{at}.js"), text);
    }
    desk
}

/// Have `desk` keep its locks at `file` and time their answers by `clock`.
pub(super) fn timed_by(desk: &mut Desk, clock: fn() -> Instant, file: &Path) {
    let runtime = crate::scripts::lock_script_runtime();
    desk.runtime.watched_locks = WatchedLocks::new(
        LockWatch::new(runtime, clock),
        crate::scripts::lock_hint_runtime(),
    );
    desk.runtime.watched_locks.open(file);
}

/// Watch `source` and have it count, waiting out what an earlier test left stuck.
fn count(desk: &mut Desk, script: &str, source: &str) {
    let deadline = Instant::now() + Duration::from_secs(60);
    let locks = &mut desk.runtime.watched_locks;
    while let Err(error) = locks.watch(script, source, None, None, false) {
        assert!(Instant::now() < deadline, "{source}: {error}");
        std::thread::sleep(Duration::from_millis(5));
    }
    locks.count(script, true, false).expect("it is listed");
}

/// A minute ahead of the engine's clock: a busy machine makes no lock late.
pub(super) fn patient() -> Instant {
    Instant::now() + Duration::from_secs(60)
}

/// What was said of the last order: a lock script's word, else the toast, as the
/// trading lock would have said it.
pub(super) fn said(account: &mut PaperAccount) -> String {
    let toast = account.take_toast().unwrap_or_default();
    account.take_lock_words().pop().map_or(toast, |word| {
        let lead = if word.level == Level::Warn {
            "lock warning - "
        } else {
            ""
        };
        format!("SIM: {lead}{}", word.text)
    })
}

/// Buy `quantity` at the market: what went, or the refusal's sentence.
fn buy(desk: &mut Desk, quantity: i64) -> Result<Decimal, String> {
    buy_told(desk, quantity).map(|(went, _)| went)
}

/// [`buy`], and what was said as the order went.
fn buy_told(desk: &mut Desk, quantity: i64) -> Result<(Decimal, String), String> {
    let held = |desk: &mut Desk| {
        let open = account(desk).position_summary();
        open.map_or(Decimal::ZERO, |open| open.quantity)
    };
    let before = held(desk);
    let order = OrderIntent::market(Side::Buy, quantity.into());
    match account(desk).try_place_intent(order) {
        Ok(_) => {}
        Err(EntryRefusal::Lock(why)) => return Err(why.sentence),
        Err(other) => panic!("{other:?}"),
    }
    let said = said(account(desk));
    account(desk).on_trade(&quantick_session::tab::test_support::trade(1));
    Ok((held(desk) - before, said))
}

#[test]
fn each_answer_and_the_strictest_of_several_reach_the_order() {
    let _healthy = healthy();
    let cases: [(&[&str], Result<i64, &str>, &str); 8] = [
        (&[NOTHING], Ok(3), ""),
        (&[WARNS], Ok(3), "Warns: careful"),
        (&[TO_TWO], Ok(2), "trimmed to 2 by Two: enough"),
        (&[REFUSES], Err("Refuses: not now"), ""),
        (
            &[TO_TWO, WARNS, TO_ONE, NOTHING],
            Ok(1),
            "trimmed to 1 by One: less",
        ),
        (&[TO_TWO, REFUSES, WARNS], Err("Refuses: not now"), ""),
        (
            &[NOTHING, LOCKS[3].1],
            Err("Throws counts, but it gave no answer"),
            "",
        ),
        (
            &[TO_ONE, LOCKS[4].1],
            Err("Loops counts, but it gave no answer"),
            "",
        ),
    ];
    for (texts, went, said) in cases {
        let mut desk = counting(patient, texts);
        // The same frame it was switched on in, and a later one.
        for frame in ["the same", "a later"] {
            let answer = buy_told(&mut desk, 3);
            match (&answer, went) {
                (Ok((quantity, told)), Ok(expected)) => {
                    assert_eq!(*quantity, expected.into(), "{texts:?}");
                    assert!(told.contains(said), "{texts:?}, {frame} frame: {told}");
                }
                (Err(why), Err(expected)) => assert!(why.starts_with(expected), "{why}"),
                _ => panic!("{texts:?}, {frame} frame: {answer:?}"),
            }
            live(&mut desk, 5..=6);
        }
    }
}

#[test]
fn sixteen_locks_are_all_asked_and_a_restart_asks_them_again() {
    let _healthy = healthy();
    let mut texts = [NOTHING; 16];
    texts[7] = CLOSE;
    let mut desk = counting(patient, &texts);
    let refused = buy(&mut desk, 1).expect_err("the eighth refuses");
    assert!(refused.contains("Close"), "{refused}");
    live(&mut desk, 5..=6);
    // The bars are the prints the chart held, the newest one second's.
    assert_eq!(buy(&mut desk, 1), Err("Close: close 106".to_owned()));
    let decided = desk.runtime.watched_locks.counting().take_decided();
    assert_eq!(decided.last().map(|decided| decided.locks.len()), Some(16));

    let file = desk.dir.join(quantick_stores::watched_locks::FILE);
    let mut again = Desk::new();
    timed_by(&mut again, patient, &file);
    live(&mut again, 1..=8);
    assert_eq!(buy(&mut again, 1), Err("Close: close 108".to_owned()));
}

#[test]
fn a_lock_from_a_plugin_folder_counts_on_after_the_folder_is_changed_or_gone() {
    use quantick_stores::script_library::{LoadedScript, ScriptLibrary};
    let _healthy = healthy();
    let mut desk = counting(patient, &[]);
    let plugins = desk.dir.join("plugins");
    let pack = plugins.join("pack");
    std::fs::create_dir_all(&pack).unwrap();
    let manifest = "schema = 1\nid = \"pack\"\nname = \"Pack\"\nshort_name = \"PCK\"\n\
                    chip = \"P\"\nversion = \"1\"\ncapabilities = [\"scripts\"]\n";
    std::fs::write(pack.join("plugin.toml"), manifest).unwrap();
    std::fs::write(pack.join("refuses.js"), REFUSES).unwrap();
    let scripts = desk.dir.join("scripts");
    let library = || {
        let mut library = ScriptLibrary::scan_dir(&scripts);
        library.add_plugins(&plugins);
        library.load("pack/refuses.js")
    };
    let LoadedScript::Read { text, .. } = library() else {
        panic!("the folder's script is listed");
    };
    assert_eq!(
        buy(&mut desk, 1),
        Ok(Decimal::ONE),
        "nothing counts by itself"
    );

    count(&mut desk, "pack/refuses.js", &text);
    let refused = Err("Refuses: not now".to_owned());
    std::fs::write(pack.join("refuses.js"), NOTHING).unwrap();
    assert_eq!(buy(&mut desk, 1), refused);
    std::fs::remove_dir_all(&pack).unwrap();
    assert!(matches!(library(), LoadedScript::Missing { .. }));
    assert_eq!(buy(&mut desk, 1), refused);

    let file = desk.dir.join(quantick_stores::watched_locks::FILE);
    let mut again = Desk::new();
    timed_by(&mut again, patient, &file);
    live(&mut again, 1..=8);
    assert_eq!(buy(&mut again, 1), refused);
}

/// Long 2 at 104 stopped at 90, with a buy limit of 1 at 80 stopped at 70.
fn holding(desk: &mut Desk) {
    let stopped = |stop: i64| Bracket::whole(Some(stop.into()), None);
    let two = OrderIntent::market(Side::Buy, Decimal::TWO).with_bracket(stopped(90));
    account(desk)
        .try_place_intent(two)
        .expect("nothing counts yet");
    live(desk, 5..=5);
    let resting = OrderIntent::limit(Side::Buy, Decimal::ONE, 80.into()).with_bracket(stopped(70));
    account(desk).try_place_intent(resting).expect("it rests");
}

type Exit = fn(&mut PaperAccount) -> bool;

const EXITS: [(&str, Exit); 6] = [
    ("a close", |account| {
        let _ = account.close_position();
        account.on_trade(&quantick_session::tab::test_support::trade(6));
        account.position_summary().is_none()
    }),
    ("a flatten", |account| {
        let _ = account.flatten();
        account.on_trade(&quantick_session::tab::test_support::trade(6));
        account.position_summary().is_none()
    }),
    ("a sell of one held", |account| {
        let one = OrderIntent::market(Side::Sell, Decimal::ONE);
        account.try_place_intent(one).is_ok()
    }),
    ("a cancel", |account| {
        let resting = (account.working_orders().iter()).find(|order| !order.is_protective());
        let id = resting.expect("it rests").id;
        !account.cancel_order(id).is_empty()
    }),
    ("a closer stop", |account| {
        account.set_position_bracket(Some(95.into()), None).is_ok()
    }),
    ("a closer stop on the order", |account| {
        let resting = (account.working_orders().iter()).find(|order| !order.is_protective());
        let id = resting.expect("it rests").id;
        let closer = Bracket::whole(Some(75.into()), None);
        account.set_order_bracket(id, closer).is_ok()
    }),
];

#[test]
fn a_stuck_lock_refuses_entries_soon_and_no_exit_waits_for_it() {
    let _alone = (STUCK_ALONE.write()).unwrap_or_else(PoisonError::into_inner);
    let mut desk = counting(Instant::now, &[]);
    holding(&mut desk);
    count(&mut desk, "stuck.js", STUCK);
    // Late here, perhaps: a text no other test asks.
    count(&mut desk, "nothing.js", &format!("{NOTHING} // beside"));
    for press in 0..3 {
        let from = Instant::now();
        let refused = buy(&mut desk, 1).expect_err("nobody answers");
        // The limit is 30 ms; the rest is for a busy machine.
        assert!(from.elapsed() < Duration::from_secs(5), "press {press}");
        assert!(refused.starts_with("Stuck counts, but it"), "{refused}");
        assert!(refused.contains("trade.lock.script.stop"), "{refused}");
    }
    let decided = desk.runtime.watched_locks.counting().take_decided();
    assert_eq!(decided.len(), 3);
    assert!(
        decided
            .iter()
            .all(|decided| decided.outcome == Outcome::Refused)
    );
    let loosened = account(&mut desk).set_position_bracket(Some(80.into()), None);
    assert!(loosened.is_err());
    let _ = desk.runtime.watched_locks.counting().take_decided();

    // Each exit from the same position, with a lock whose step is still stuck.
    for (at, (name, exit)) in EXITS.into_iter().enumerate() {
        let mut desk = counting(Instant::now, &[]);
        holding(&mut desk);
        // A text of its own: the one before may not have ended yet.
        count(&mut desk, "stuck.js", &format!("{STUCK} // {at}"));
        assert!(buy(&mut desk, 1).is_err(), "{name}: it counts");
        let _ = desk.runtime.watched_locks.counting().take_decided();
        assert!(exit(account(&mut desk)), "{name}");
        let asked = desk.runtime.watched_locks.counting().take_decided();
        assert!(asked.is_empty(), "{name}: {asked:?}");
    }
    // Each text loads again once its thread has ended.
    let mut desk = counting(Instant::now, &[STUCK]);
    for at in 0..EXITS.len() {
        count(&mut desk, "stuck.js", &format!("{STUCK} // {at}"));
    }
}

#[test]
fn a_lock_stuck_without_an_order_keeps_no_order_waiting() {
    let _alone = (STUCK_ALONE.write()).unwrap_or_else(PoisonError::into_inner);
    let text = STUCK.replace(
        "{}, () => {",
        "{ standing: true }, (ask) => {\n  if (ask.kind !== \"standing\") return;",
    );
    let mut desk = counting(patient, &[text.as_str()]);
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut print = 4;
    while !matches!(
        desk.runtime.watched_locks.counting().standing()[..],
        [(_, Some(Err(_)))]
    ) {
        assert!(Instant::now() < deadline, "no answer came");
        print += 1;
        live(&mut desk, print..=print);
        std::thread::sleep(Duration::from_millis(1));
    }
    // Its own text still runs there; an order's engine of it loads and answers.
    for press in 0..3 {
        assert_eq!(buy(&mut desk, 1), Ok(Decimal::ONE), "press {press}");
    }
    let bar = desk.runtime.active_tab().paper.trade_bar("");
    assert_eq!(bar.blocked, None);
}

#[test]
fn a_brokers_session_is_the_same_with_a_lock_that_would_refuse_all_of_it() {
    let _healthy = healthy();
    for route in [TradeMode::Demo, TradeMode::Real] {
        let (_, without) = session(Some(route), None);
        for source in [REFUSES, LOCKS[4].1] {
            let (mut desk, with) = session(Some(route), Some((source, true)));
            assert_eq!(with, without, "{route:?}");
            assert!(
                desk.runtime
                    .watched_locks
                    .counting()
                    .take_decided()
                    .is_empty()
            );
            // It is watched there.
            let deadline = Instant::now() + Duration::from_secs(60);
            while desk.runtime.watched_locks.watch.after(0).next().is_none() {
                assert!(Instant::now() < deadline, "no answer came");
                desk.runtime.drain_tabs(&test_config());
            }
        }
    }
    // One with nothing to say changes nothing on the simulator either.
    let (_, without) = session(None, None);
    assert_eq!(session(None, Some((NOTHING, true))).1, without);
}

#[test]
fn a_strategys_order_is_judged_by_the_print_that_sent_it() {
    let _healthy = healthy();
    let mut desk = counting(patient, &[CLOSE]);
    arm(&mut desk);
    live(&mut desk, 5..=7);
    let answers: Vec<_> = desk.runtime.watched_locks.watch.after(0).collect();
    assert!(!answers.is_empty());
    for answered in answers {
        assert_eq!(answered.outcome, Some(Outcome::Refused));
        let Ok(quantick_indicators::javascript::LockAnswer::Refuse(why, _)) = &answered.answer
        else {
            panic!("{answered:?}");
        };
        let last = answered.ask.last.clone().expect("a price");
        assert_eq!(*why, format!("close {last}"));
    }
    let account = account(&mut desk);
    assert!(account.is_flat() && account.working_orders().is_empty());
}

/// Not a test of speed: prints what an order costs with 0, 1, 4 and 16 locks.
/// `cargo test --release -p quantick-shell-runtime --lib order_costs -- --ignored
/// --nocapture`
#[test]
#[ignore = "prints timings, asserts nothing"]
fn what_an_order_costs() {
    let reads = CLOSE
        .replace("{ refuse:", "{ warn:")
        .replace("\"1s\": 1", "\"1s\": 50");
    for (name, text) in [("no bars", NOTHING), ("fifty bars", reads.as_str())] {
        for locks in [0_usize, 1, 4, 16] {
            let mut desk = counting(Instant::now, &vec![text; locks]);
            live(&mut desk, 5..=400);
            let mut spent: Vec<Duration> = Vec::new();
            for order in 0..200_u64 {
                std::thread::sleep(Duration::from_millis(5));
                let from = Instant::now();
                let side = if order % 2 == 0 {
                    Side::Buy
                } else {
                    Side::Sell
                };
                let price = Decimal::from(if order % 2 == 0 { 80 } else { 900 });
                let resting = OrderIntent::limit(side, Decimal::ONE, price);
                let sent = account(&mut desk).try_place_intent(resting);
                spent.push(from.elapsed());
                assert!(sent.is_ok(), "{sent:?}");
                let _ = account(&mut desk).cancel_all_orders();
                live(&mut desk, 401 + order..=401 + order);
            }
            spent.sort_unstable();
            let at = |part: usize| spent[(spent.len() - 1) * part / 100];
            println!(
                "{name}, {locks} locks: median {:?}, p95 {:?}, most {:?}",
                at(50),
                at(95),
                at(100)
            );
        }
    }
}
