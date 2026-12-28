//! A throwaway try of an edited copy of the entry-risk lock: what an author who
//! read only the help expects, beside what came. Every test ends in a panic, so
//! that its table is printed.

use super::*;
use quantick_trading::ExitPart;

const MINE: &str = "my-risk.js";

/// The copy: 150 points in place of 250, and one sentence.
fn copy() -> String {
    let text = ENTRY_RISK_LOCK
        .replacen(
            r#"input.float("Most points, each contract", 250,"#,
            r#"input.float("Most points, each contract", 150,"#,
            1,
        )
        .replacen(
            "return no(`risk too high: ${where}, over ${mostAlone}`, {",
            "return no(`too far for any contract: ${where}, over ${mostAlone}`, {",
            1,
        );
    assert!(text.contains("150,") && text.contains("too far for any"));
    text
}

#[derive(Default)]
struct Table {
    rows: Vec<String>,
    off: usize,
}

impl Table {
    /// `want`: parts the answer must have.
    fn row(&mut self, name: &str, want: &[&str], got: &str) {
        let same = want.iter().all(|part| got.contains(part));
        self.off += usize::from(!same);
        let mark = if same { "  ok" } else { "DIFF" };
        self.rows
            .push(format!("{mark} | {name} | want {want:?} | got {got}"));
    }

    fn note(&mut self, name: &str, got: &str) {
        self.rows.push(format!("note | {name} | {got}"));
    }

    fn print(self, name: &str) {
        panic!(
            "CLEAN-TRY {name}: {} off\n{}\nEND-TRY",
            self.off,
            self.rows.join("\n")
        );
    }
}

fn dec(text: &str) -> Decimal {
    text.parse().expect("a decimal")
}

impl App {
    fn call(&mut self, id: &str, input: &Value) -> Result<Value, (String, bool)> {
        self.host.invoke(id, input)
    }

    /// The copy saved and watched; its values are as written.
    fn copied() -> Self {
        let home = ScratchDir::new("entry-risk-copy");
        let mut host = Host::open(&home);
        let save = json!({ "name": MINE, "source": copy(), "role": "lock" });
        host.invoke("script.save", &save).expect("saved");
        let watch = json!({ "script": MINE });
        host.invoke("trade.lock.script.watch", &watch)
            .expect("watched");
        Self {
            host,
            home,
            tab: 0,
            now_ms: NOON,
            price: PRICE,
            prints: 0,
        }
    }

    fn mine(values: Option<&Value>, away: i64) -> Self {
        let mut app = Self::copied();
        if let Some(values) = values {
            app.set_mine(None, values).expect("set");
        }
        app.count_mine(true).expect("counts");
        app.play(Vec::new());
        app.candles(away);
        app
    }

    fn set_mine(&mut self, asset: Option<&str>, values: &Value) -> Result<Value, (String, bool)> {
        let mut input = json!({ "script": MINE, "values": values });
        if let Some(asset) = asset {
            input["asset"] = json!(asset);
        }
        self.call("trade.lock.script.inputs.set", &input)
    }

    fn count_mine(&mut self, counts: bool) -> Result<Value, (String, bool)> {
        self.call(
            "trade.lock.script.count",
            &json!({ "script": MINE, "counts": counts }),
        )
    }

    /// Any order: its decision in a line, or how it went without one.
    fn send(&mut self, order: OrderIntent) -> String {
        self.sent(order).0
    }

    fn sent(&mut self, order: OrderIntent) -> (String, Option<Decision>) {
        let locks = Rc::clone(self.host.desk.runtime.watched_locks.counting());
        let _ = locks.take_decided();
        let went = match self.account().try_place_intent(order) {
            Ok(_) => "went".to_owned(),
            Err(why) => format!("not sent: {}", why.sentence()),
        };
        let decided = locks.take_decided().pop().map(|decided| decided.row());
        let told = decided
            .as_ref()
            .map_or_else(|| format!("not asked, {went}"), line);
        (told, decided)
    }

    fn market(&mut self, side: Side, quantity: &str, stop: Option<i64>) -> String {
        let order = OrderIntent::market(side, dec(quantity)).with_bracket(stopped(stop));
        self.send(order)
    }

    fn tick(&mut self) {
        self.print(self.price);
    }

    fn holds(&mut self) -> String {
        self.held()
            .map_or_else(|| "flat".to_owned(), |(side, q)| format!("{side:?} {q}"))
    }

    fn resting(&mut self) -> usize {
        let orders = self.account().working_orders().iter();
        orders.filter(|order| !order.is_protective()).count()
    }
}

fn wide() -> Value {
    json!({ "most": float("250") })
}

#[test]
fn a_named_calls() {
    let _healthy = healthy();
    let mut t = Table::default();
    let mut app = App::copied();
    let checked = app.call("script.check", &json!({ "source": copy() }));
    t.note("script.check", &format!("{checked:?}"));
    let again = json!({ "name": MINE, "source": copy(), "role": "lock" });
    let saved = app.call("script.save", &again);
    t.note("script.save again", &format!("{saved:?}"));
    app.candles(200);
    // An asset nobody has: the refusal should name those there are.
    let nowhere = app.set_mine(Some("WIN"), &json!({ "most": float("100") }));
    t.row(
        "asset not here is refused",
        &["Err"],
        &format!("{nowhere:?}"),
    );
    let asset = app.account().lock_at().asset.to_owned();
    // The help shows only float, with its value as text: an int by the same shape.
    let text = json!({ "candles": { "type": "int", "value": "6" } });
    let text = app.set_mine(None, &text);
    t.row(
        "int written as the help's float",
        &["Ok"],
        &format!("{text:?}"),
    );
    let bad = app.set_mine(None, &json!({ "minutes": int(9) }));
    t.row("5 minutes at most", &["Err"], &format!("{bad:?}"));
    let own = app.set_mine(Some(&asset), &json!({ "most": float("250") }));
    t.row("a value for one asset", &["Ok"], &format!("{own:?}"));
    let counts = app.count_mine(true);
    t.row("count", &["Ok"], &format!("{counts:?}"));
    app.play(Vec::new());
    t.row(
        "the asset's 250 holds",
        &["nothing; sent 2"],
        &app.market(Buy, "2", Some(-200)),
    );
    app.tick();
    let deadline = Instant::now() + Duration::from_secs(20);
    let answers = loop {
        app.play(Vec::new());
        let read = app.call("trade.lock.script.answers", &json!({}));
        let read = read.expect("reads")["answers"].clone();
        if read.as_array().is_some_and(|list| !list.is_empty()) || Instant::now() > deadline {
            break read;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    t.row(
        "answers",
        &["\"says\":\"nothing\"", "\"became\":\"sent\""],
        &answers.to_string(),
    );
    let looser = app.set_mine(Some(&asset), &json!({ "most": float("350") }));
    t.row(
        "looser after a trade waits",
        &["waits_until_next_session\": Bool(true)"],
        &format!("{looser:?}"),
    );
    let tighter = app.set_mine(Some(&asset), &json!({ "mostAlone": float("190") }));
    t.row("tighter after a trade", &["Ok"], &format!("{tighter:?}"));
    let _ = app.account().flatten();
    app.tick();
    t.row(
        "tighter holds at once",
        &["refuse: too far for any contract", "200", "over 190"],
        &app.market(Buy, "1", None),
    );
    // Saved anew while it counts: the help says a new text waits.
    let text = copy().replace("too far for any contract", "third wording");
    let save = json!({ "name": MINE, "source": text, "role": "lock", "replace": true });
    let saved = app.call("script.save", &save);
    t.note("script.save of a new text", &format!("{saved:?}"));
    t.note("the wording then", &app.market(Buy, "1", None));
    let watch = app.call("trade.lock.script.watch", &json!({ "script": MINE }));
    let watch = watch.expect("watched");
    t.note(
        "watch again waits",
        &watch["waits_until_next_session"].to_string(),
    );
    t.row(
        "the old text answers today",
        &["too far for any contract"],
        &app.market(Buy, "1", None),
    );
    let stop = app.call("trade.lock.script.stop", &json!({ "script": MINE }));
    t.row(
        "stop waits too",
        &["waits_until_next_session\": Bool(true)"],
        &format!("{stop:?}"),
    );
    t.row(
        "and still refuses today",
        &["refuse"],
        &app.market(Buy, "1", None),
    );
    t.print("named calls");
}

/// "Contracts in the total times the most points for each: the most points at
/// risk in all." The copy: 2 x 150 = 300.
#[test]
fn b_stated_total() {
    let _healthy = healthy();
    let mut t = Table::default();
    let mut one = |away: i64, q: &str, stop: Option<i64>, name: &str, want: &[&str]| {
        let mut app = App::mine(None, away);
        let got = app.market(Buy, q, stop);
        app.tick();
        let holds = app.holds();
        t.row(name, want, &format!("{got}; holds {holds}"));
    };
    one(150, "2", None, "2 at 150 is 300", &["nothing; sent 2"]);
    one(151, "2", None, "2 at 151", &["trim 1: "]);
    one(400, "1", None, "1 at 400, allowed alone", &["sent 1"]);
    one(
        401,
        "1",
        None,
        "1 at 401",
        &["refuse: too far for any contract", "holds flat"],
    );
    one(100, "3", None, "3 at 100 is 300", &["nothing; sent 3"]);
    one(130, "3", None, "3 at 130 is 390, over 300", &["trim 2: "]);
    one(100, "4", None, "4 at 100 is 400, over 300", &["trim 3: "]);
    for (away, before, stop, name) in [
        (
            100,
            -200,
            None,
            "holding 200, 1 more at 200 is 400, over 300",
        ),
        (
            100,
            -150,
            Some(-200),
            "holding 150, a stop of 200 for both is 400, over 300",
        ),
    ] {
        let mut app = App::mine(None, away);
        app.market(Buy, "1", Some(before));
        app.tick();
        let got = app.market(Buy, "1", stop);
        t.row(name, &["refuse"], &got);
    }
    t.print("stated total");
}

/// The values of the template: a total of 500.
#[test]
fn c_orders() {
    let _healthy = healthy();
    let mut t = Table::default();

    // Three before the market prints once.
    let mut app = App::mine(Some(&wide()), 100);
    for (at, want) in ["nothing; sent 1", "nothing; sent 1", "refuse"]
        .iter()
        .enumerate()
    {
        let got = app.market(Buy, "1", Some(-250));
        t.row(&format!("in one tick, order {}", at + 1), &[want], &got);
    }
    app.tick();
    t.row("then holds", &["Buy 2"], &app.holds());

    // Resting ones fill the total; a cancel frees it.
    let mut app = App::mine(Some(&wide()), 100);
    let rest = |price: i64, stop: i64| {
        OrderIntent::limit(Buy, Decimal::ONE, at(price)).with_bracket(stopped(Some(stop)))
    };
    let got = app.send(rest(-50, -300));
    t.row("resting 250", &["nothing"], &got);
    let got = app.send(rest(-60, -300));
    t.row("resting 240 more", &["nothing"], &got);
    let got = app.send(rest(-70, -300));
    t.row("a third resting", &["refuse"], &got);
    let id = app
        .account()
        .working_orders()
        .iter()
        .next()
        .expect("rests")
        .id;
    let _ = app.account().cancel_order(id);
    t.row("a cancel goes", &["1"], &app.resting().to_string());
    let got = app.send(rest(-70, -300));
    t.row("and frees its risk", &["nothing"], &got);

    // Stop entries go by their trigger.
    for (trigger, want) in [(300, "nothing; sent 1"), (301, "refuse")] {
        let mut app = App::mine(Some(&wide()), 100);
        let got = app.send(OrderIntent::stop(Buy, Decimal::ONE, at(trigger)));
        t.row(&format!("a buy stop at +{trigger}"), &[want], &got);
    }

    // Parts of a contract.
    for (away, quantity, want) in [
        (400, "0.5", "sent 0.5"),
        (401, "0.5", "refuse"),
        (300, "1.5", "sent 1"),
        (250, "2.5", "sent 2"),
        (100, "4.5", "sent 4.5"),
    ] {
        let mut app = App::mine(Some(&wide()), away);
        let (got, row) = app.sent(OrderIntent::market(Buy, dec(quantity)));
        app.tick();
        let holds = app.holds();
        let step = row.map(|row| row.question["step"].clone());
        let name = format!("{quantity} at {away}");
        t.row(
            &name,
            &[want],
            &format!("{got}; holds {holds}; step {step:?}"),
        );
    }

    // Reversals with candles too far: only what closes goes.
    for (held, order, want) in [
        ("1", "3", "sent 1"),
        ("0.5", "3", "sent 0.5"),
        ("1", "1.5", "sent 1"),
    ] {
        let mut app = App::mine(Some(&wide()), 100);
        app.market(Buy, held, Some(-400));
        app.tick();
        app.print(PRICE + 450);
        app.print(PRICE);
        let got = app.market(Sell, order, None);
        app.tick();
        let holds = app.holds();
        let name = format!("holding {held}, sell {order}, too far");
        t.row(
            &name,
            &["trim", want, "holds flat"],
            &format!("{got}; holds {holds}"),
        );
    }

    // Two stops of one order.
    let ladder = |parts: &[(i64, i64)]| {
        let parts: Vec<ExitPart> = parts
            .iter()
            .map(|(quantity, stop)| ExitPart {
                quantity: Some(Decimal::from(*quantity)),
                stop_loss: Some(at(*stop)),
                take_profit: None,
            })
            .collect();
        Bracket::ladder(&parts).expect("a ladder")
    };
    for (stops, want) in [
        (vec![(1, -100), (1, -250)], "nothing; sent 2"),
        (vec![(1, -100), (1, -300)], "trim 1"),
        (vec![(1, -100), (1, -401)], "refuse"),
    ] {
        let mut app = App::mine(Some(&wide()), 50);
        let order = OrderIntent::market(Buy, Decimal::TWO).with_bracket(ladder(&stops));
        let got = app.send(order);
        app.tick();
        let holds = app.holds();
        let left: Vec<_> = app
            .account()
            .working_orders()
            .iter()
            .map(|order| (order.quantity, order.price))
            .collect();
        t.row(
            &format!("2 with stops {stops:?}"),
            &[want],
            &format!("{got}; holds {holds}; stops {left:?}"),
        );
    }

    // Moving a resting order, its own stop left behind.
    let mut app = App::mine(Some(&wide()), 100);
    app.send(rest(-50, -300));
    let got = app.tell(Reprice(-20));
    t.row("moved to 280 from its stop", &["nothing"], &got);
    let got = app.tell(Reprice(150));
    t.row("moved to 450 from its stop", &["refuse"], &got);
    let prices: Vec<_> = app
        .account()
        .working_orders()
        .iter()
        .map(|order| order.price)
        .collect();
    t.row("it stays where it was", &["99980"], &format!("{prices:?}"));
    t.print("orders");
}

/// "A close, a reduction or a cancel always goes."
#[test]
fn d_ways_out() {
    let _healthy = healthy();
    let mut t = Table::default();
    // Holding 2, one resting, then the candles go far and the price comes back.
    let stuck = || {
        let mut app = App::mine(Some(&wide()), 100);
        app.market(Buy, "2", Some(-200));
        app.tick();
        let rest = OrderIntent::limit(Buy, dec("0.1"), at(-150));
        app.send(rest.with_bracket(stopped(Some(-190))));
        app.print(PRICE + 450);
        app.print(PRICE);
        app
    };
    let mut app = stuck();
    t.row(
        "it holds before",
        &["Buy 2, 1 rest"],
        &format!("{}, {} rest", app.holds(), app.resting()),
    );
    t.row(
        "a sell of 1",
        &["not asked, went"],
        &app.market(Sell, "1", None),
    );
    app.tick();
    t.row("holds 1", &["Buy 1"], &app.holds());
    let _ = app.account().close_position();
    app.tick();
    t.row("the close", &["flat"], &app.holds());

    let mut app = stuck();
    let id = app
        .account()
        .working_orders()
        .iter()
        .find(|order| !order.is_protective())
        .expect("rests")
        .id;
    let _ = app.account().cancel_order(id);
    t.row("the cancel", &["0"], &app.resting().to_string());
    let moved = app.account().set_position_bracket(Some(at(-50)), None);
    t.row(
        "a nearer stop",
        &["true"],
        &format!("{} {moved:?}", moved.is_ok()),
    );
    let _ = app.account().flatten();
    app.tick();
    t.row("the flatten", &["flat"], &app.holds());

    // An exit already rests; a market sell of all is still a close.
    let mut app = stuck();
    let exit = OrderIntent::limit(Sell, Decimal::TWO, at(700));
    let got = app.send(exit);
    t.row("a resting exit of all", &["went"], &got);
    let got = app.market(Sell, "2", None);
    app.tick();
    t.row(
        "beside it a market sell of all",
        &["Sell-free: went", "flat"],
        &format!("Sell-free: {got}; {}", app.holds()),
    );

    // The same with half resting.
    let mut app = stuck();
    app.send(OrderIntent::limit(Sell, Decimal::ONE, at(700)));
    let got = app.market(Sell, "2", None);
    app.tick();
    t.row(
        "half rests, a market sell of all",
        &["flat"],
        &format!("{got}; {}", app.holds()),
    );

    // No stop at all: adding is refused, leaving is not.
    let mut app = App::mine(Some(&wide()), 100);
    app.market(Buy, "1", None);
    app.tick();
    t.row(
        "adding to one without a stop",
        &["refuse"],
        &app.market(Buy, "1", None),
    );
    t.row(
        "selling it",
        &["not asked, went"],
        &app.market(Sell, "1", None),
    );
    app.tick();
    t.row("flat", &["flat"], &app.holds());
    t.print("ways out");
}

#[test]
fn e_question_and_restart() {
    let _healthy = healthy();
    let mut t = Table::default();
    for reply in [Reply::Yes, Reply::No, Reply::None] {
        let mut app = App::mine(Some(&wide()), 100);
        app.market(Buy, "1", Some(-200));
        app.tick();
        app.print(PRICE + 401);
        // A short that opens is refused from here: 401 over the price it goes at.
        app.print(PRICE);
        let _ = app.account().close_position();
        app.tick();
        let name = format!("{reply:?}");
        t.row(
            &format!("{name}: refused"),
            &["refuse: too far"],
            &app.market(Sell, "1", None),
        );
        let (now, now_ms) = (Instant::now(), app.now_ms);
        let paper = &mut app.host.desk.runtime.active_tab_mut().paper;
        paper.settle_lock_words(now, now_ms, Some(0));
        let asked = paper
            .lock_notices()
            .question()
            .map(|(asks, left)| format!("{} {left}", asks.text));
        t.row(
            &format!("{name}: asks"),
            &["Pause for 15 minutes? 10"],
            &format!("{asked:?}"),
        );
        if reply == Reply::None {
            paper.settle_lock_words(now + Duration::from_secs(10), now_ms, Some(0));
        } else if let Err(error) = paper.answer_lock_question("pause", reply) {
            t.note("answer refused", &format!("{error:?}"));
        }
        app.tick();
        t.row(&format!("{name}: sends nothing"), &["flat"], &app.holds());
        // Near orders right after.
        let near = OrderIntent::market(Buy, Decimal::ONE);
        let (got, row) = app.sent(near);
        app.tick();
        let holds = app.holds();
        let answers = row.map(|row| row.locks[0].answers.clone());
        let want: &[&str] = if reply == Reply::Yes {
            &["not sent", "flat"]
        } else {
            &["sent 1", "Buy 1"]
        };
        t.row(
            &format!("{name}: a near buy after"),
            want,
            &format!("{got}; {holds}; answers {answers:?}"),
        );
        if reply != Reply::Yes {
            continue;
        }
        app.host.restart(&app.home);
        app.play(Vec::new());
        // Twelve minutes on: still paused after the restart.
        app.candles(100);
        t.row(
            "paused after a restart",
            &["not sent"],
            &app.market(Buy, "1", None),
        );
        app.candles(100);
        t.row(
            "over 15 minutes later",
            &["nothing; sent 1"],
            &app.market(Buy, "1", None),
        );
    }

    // Leaving while paused.
    let mut app = App::mine(Some(&wide()), 100);
    app.market(Buy, "2", Some(-200));
    app.tick();
    let rest = OrderIntent::limit(Buy, dec("0.1"), at(-150));
    app.send(rest.with_bracket(stopped(Some(-190))));
    let far = OrderIntent::stop(Buy, Decimal::ONE, at(500));
    let got = app.send(far);
    t.row("a far stop entry", &["refuse"], &got);
    let (now, now_ms) = (Instant::now(), app.now_ms);
    let paper = &mut app.host.desk.runtime.active_tab_mut().paper;
    paper.settle_lock_words(now, now_ms, Some(0));
    let answered = paper.answer_lock_question("pause", Reply::Yes);
    t.row("yes", &["Ok"], &format!("{answered:?}"));
    t.row(
        "paused, a reduction",
        &["went"],
        &app.market(Sell, "1", None),
    );
    app.tick();
    t.row("holds 1", &["Buy 1"], &app.holds());
    let id = app
        .account()
        .working_orders()
        .iter()
        .find(|order| !order.is_protective())
        .map(|order| order.id);
    if let Some(id) = id {
        let _ = app.account().cancel_order(id);
    }
    t.row("paused, the cancel", &["0"], &app.resting().to_string());
    let got = app.market(Sell, "2", None);
    app.tick();
    t.note(
        "paused, sell 2 while holding 1",
        &format!("{got}; {}", app.holds()),
    );
    let turned = app.account().try_reverse_position(Bracket::none());
    app.tick();
    t.row(
        "paused, a reversal opens nothing",
        &["flat"],
        &format!("{}; {turned:?}", app.holds()),
    );
    app.market(Buy, "1", None);
    app.tick();
    t.row("still flat", &["flat"], &app.holds());

    // A restart keeps the text, the values of an asset and that it counts.
    let mut app = App::copied();
    app.candles(200);
    let asset = app.account().lock_at().asset.to_owned();
    app.set_mine(Some(&asset), &json!({ "mostAlone": float("180") }))
        .expect("set");
    app.count_mine(true).expect("counts");
    app.play(Vec::new());
    t.row(
        "before a restart",
        &["200 points away, over 180"],
        &app.market(Buy, "1", None),
    );
    app.host.restart(&app.home);
    app.play(Vec::new());
    t.note("right after", &app.market(Buy, "1", None));
    app.candles(200);
    t.row(
        "after it",
        &["refuse: too far for any contract", "over 180"],
        &app.market(Buy, "1", None),
    );
    app.add_tab("ETHUSDT", SessionSource::Live);
    app.candles(200);
    t.row(
        "another asset goes by the common 150 and 400",
        &["trim 1", "over 150"],
        &app.market(Buy, "2", None),
    );
    t.print("question and restart");
}

/// The most the account may lose by the help's words, if `sent` contracts go:
/// each to the farthest stop that may become its own.
fn worst(row: &Decision, sent: Decimal) -> Decimal {
    let number = |value: &Value| -> Decimal {
        value
            .as_str()
            .unwrap_or_else(|| panic!("no number: {value} in {}", row.question))
            .parse()
            .expect("a decimal")
    };
    let asked = &row.question;
    let buy = asked["side"] == "buy";
    let lost = |from: Decimal, to: Decimal| if buy { from - to } else { to - from };
    let stops = |of: &Value| -> Vec<Decimal> {
        let list = of
            .as_array()
            .unwrap_or_else(|| panic!("{of} in {}", row.question));
        list.iter().map(|stop| number(&stop["price"])).collect()
    };
    let far = |from: Decimal, all: &[Decimal]| {
        all.iter()
            .map(|to| lost(from, *to))
            .fold(Decimal::ZERO, Decimal::max)
    };
    let candles = &row.bars["1m"].as_array().expect("known")[..5];
    let end = if buy { "low" } else { "high" };
    let ends = candles.iter().map(|bar| number(&bar[end]));
    let extreme = if buy { ends.min() } else { ends.max() }.expect("five");
    let own = stops(&asked["stops"]);
    let orders: Vec<&Value> = asked["orders"]
        .as_array()
        .unwrap_or_else(|| panic!("orders in {asked}"))
        .iter()
        .filter(|order| order["side"] == asked["side"])
        .collect();
    let mut coming = own.clone();
    for order in &orders {
        coming.extend(stops(&order["stops"]));
    }
    let position = &asked["position"];
    let (mut opens, mut total) = (sent, Decimal::ZERO);
    let mut new = coming.clone();
    new.push(extreme);
    if position["side"] == asked["side"] {
        let mut held = coming.clone();
        held.extend(stops(&position["stops"]));
        total += number(&position["quantity"]) * far(number(&position["entry"]), &held);
        new.extend(stops(&position["stops"]));
    } else if position["side"] != "flat" {
        opens = (sent - number(&position["quantity"])).max(Decimal::ZERO);
    }
    for order in &orders {
        total += number(&order["quantity"]) * far(number(&order["price"]), &coming);
    }
    if opens.is_zero() {
        return Decimal::ZERO;
    }
    total + opens * far(number(&asked["price"]), &new)
}

#[test]
fn f_random_orders_never_pass_the_total() {
    random_orders("250", 500);
}

#[test]
fn g_random_orders_never_pass_the_total_of_the_copy() {
    random_orders("150", 300);
}

/// `total`: 2 contracts of `most` points. A first entry of 1 may pass it.
fn random_orders(most: &str, total: i64) {
    let _healthy = healthy();
    let total = Decimal::from(total);
    let mut t = Table::default();
    let mut seed = 2_816_u64;
    let mut dice = |sides: i64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        i64::try_from(seed >> 33).expect("31 bits") % sides
    };
    let (mut nothing, mut trims, mut refusals, mut faults, mut unasked) = (0, 0, 0, 0, 0);
    let (mut most_worst, mut most_held) = (Decimal::ZERO, Decimal::ZERO);
    let mut app = App::mine(Some(&json!({ "most": float(most) })), 100);
    for step in 0..1_500 {
        app.now_ms += 9_000;
        let price = PRICE - 200 + dice(41) * 10;
        app.print(price);
        let held = app.held();
        if dice(6) == 0 || app.resting() > 3 {
            let _ = app.account().flatten();
            let _ = app.account().cancel_all_orders();
            app.tick();
            if app.held().is_some() || app.resting() > 0 {
                t.row(&format!("step {step}: way out"), &["flat"], &app.holds());
            }
            continue;
        }
        let side = if dice(2) == 0 { Buy } else { Sell };
        let sign = if side == Buy { 1 } else { -1 };
        let half = Decimal::from(1 + dice(8)) / Decimal::TWO;
        let from = if dice(2) == 0 {
            price
        } else {
            price - sign * (10 + dice(15) * 10)
        };
        let order = if from == price {
            OrderIntent::market(side, half)
        } else {
            OrderIntent::limit(side, half, from.into())
        };
        let stop = (dice(5) != 0).then(|| Decimal::from(from - sign * (10 + dice(44) * 10)));
        let resting = app.resting();
        let (told, row) = app.sent(order.with_bracket(Bracket::whole(stop, None)));
        let closing = held.is_some_and(|(was, q)| was != side && half <= q);
        let Some(row) = row else {
            unasked += 1;
            if !closing {
                t.row(
                    &format!("step {step}: an opening order"),
                    &["asked"],
                    &format!("held {held:?}, {side:?} {half}: {told}"),
                );
            }
            app.tick();
            continue;
        };
        if closing && row.outcome["order"]["became"] != "sent" {
            t.row(
                &format!("step {step}: a reduction"),
                &["; sent"],
                &format!("held {held:?}, {side:?} {half}: {told}"),
            );
        }
        match row.locks[0].answer["says"].as_str() {
            Some("nothing") => nothing += 1,
            Some("trim") => trims += 1,
            Some("refuse") => refusals += 1,
            _ => {
                faults += 1;
                t.note(&format!("step {step}: no answer"), &told);
            }
        }
        if row.outcome["order"]["became"] == "sent" {
            let went = dec(row.outcome["order"]["quantity"]
                .as_str()
                .expect("a quantity"));
            let risk = worst(&row, went);
            most_worst = most_worst.max(risk);
            let first = went <= Decimal::ONE && held.is_none() && resting == 0;
            if risk > total && !(first && risk <= Decimal::from(400)) {
                t.row(
                    &format!("step {step}: at most the total"),
                    &["within"],
                    &format!("{risk}: {told}; {}", row.question),
                );
            }
        }
        app.tick();
        if let Some(open) = app.account().venue().position() {
            let away = open.stop_loss.map(|stop| match open.side {
                Buy => open.avg_price - stop,
                Sell => stop - open.avg_price,
            });
            let risk = away.unwrap_or_default() * open.quantity;
            most_held = most_held.max(risk);
            if risk > total && !(open.quantity <= Decimal::ONE && risk <= Decimal::from(400)) {
                t.row(
                    &format!("step {step}: held at most 500"),
                    &["within"],
                    &format!("{risk}: {open:?}"),
                );
            }
        }
    }
    t.note(
        "counts",
        &format!(
            "nothing {nothing}, trim {trims}, refuse {refusals}, no answer {faults}, not asked {unasked}, most by the words {most_worst}, most held {most_held}"
        ),
    );
    t.print("random orders");
}
