//! Every short sequence of losses, links, log-ins and unreadable positions
//! around the trading lock's one close, on the real venue behind the desk.

use quantick_paper::route::Route;
use quantick_paper::trading_lock::Verdict;
use quantick_trading::BrokerVenue;

use super::venue_stays_independent_tests::{Day, WIN};

const A: u64 = 1_234_567;
const B: u64 = 7;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    Past,
    Lost,
    LostLong,
    Back,
    LogIn(u64),
    Out,
    Garble,
    Clear,
    Halt,
}

const OPS: [Op; 10] = [
    Op::Past,
    Op::Lost,
    Op::LostLong,
    Op::Back,
    Op::LogIn(A),
    Op::LogIn(B),
    Op::Out,
    Op::Garble,
    Op::Clear,
    Op::Halt,
];

struct World {
    day: Day,
    up: bool,
    price: i64,
    /// The account on screen when the lock fired, `Some(None)` if none was.
    fired: Option<Option<u64>>,
    /// A close was sent and the link went before the bridge read it.
    lost: bool,
    /// The bridge reads what was sent before the terminal changes login.
    prompt: bool,
    out: bool,
    said: Vec<String>,
}

impl World {
    fn new(prompt: bool) -> Self {
        let mut day = Day::long(0);
        day.exchange.theirs = 2;
        Self {
            day,
            up: true,
            price: 10_000,
            fired: None,
            lost: false,
            prompt,
            out: false,
            said: Vec::new(),
        }
    }

    fn sample(&mut self) {
        let account = self.day.at(WIN);
        if let Some(said) = account.take_lock_close() {
            self.said.push(format!("{} / {}", said.title, said.message));
        }
        let fired = (account.trading_lock()).is_some_and(|lock| {
            let report = lock.report();
            let mut rows = report.routes.iter();
            rows.any(|row| row.route.eq_ignore_ascii_case("real") && row.auto_flattened.is_some())
        });
        if fired && self.fired.is_none() {
            let shown = account.broker().and_then(BrokerVenue::account);
            self.fired = Some(shown.map(|of| of.login));
        }
    }

    fn second(&mut self) {
        self.day.exchange.now = self.day.charts.now_ms;
        if self.up {
            self.day.exchange.accept();
            self.day.exchange.state();
        }
        self.day.charts.frame_after(1_000);
        self.sample();
        self.day.charts.print(WIN, self.price);
        self.sample();
    }

    fn act(&mut self, op: Op) {
        let mut seconds = 1;
        match op {
            Op::Past => self.price = 9_450,
            Op::Lost | Op::LostLong => {
                if self.up {
                    let sent = self.day.exchange.bridge.take_sent();
                    self.lost |= sent.iter().any(|line| line["type"] == "close");
                    self.day.exchange.bridge.disconnect();
                }
                self.up = false;
                if op == Op::LostLong {
                    seconds = 40;
                }
            }
            Op::Back if !self.up => {
                self.up = true;
                self.day.exchange.new_session(true);
                self.day.exchange.bridge.connect("bridge-1");
            }
            Op::Back => {}
            Op::LogIn(login) => {
                if self.up && self.prompt {
                    self.day.exchange.accept();
                }
                self.day.exchange.logged_out = false;
                self.day.exchange.other_login = login == B;
            }
            Op::Out => {
                self.out = true;
                self.day.exchange.logged_out = true;
            }
            Op::Garble => self.day.exchange.garbled = true,
            Op::Clear => self.day.exchange.garbled = false,
            Op::Halt => {
                let _ = (self.day.charts.desk).kill(&mut self.day.charts.tabs, true);
            }
        }
        self.day.exchange.price = self.price;
        for _ in 0..seconds {
            self.second();
        }
    }

    fn closes(&mut self) -> (usize, usize) {
        let log = &self.day.exchange.log;
        let on = |what: &str| log.iter().filter(|line| line.starts_with(what)).count();
        (on("close -"), on("close on another login"))
    }

    fn stay(&mut self, login: u64) {
        self.act(Op::LogIn(login));
        for _ in 0..6 {
            self.second();
        }
    }

    fn judge(&mut self, ops: &[Op]) -> Result<(), String> {
        for op in ops {
            self.act(*op);
        }
        for op in [Op::Clear, Op::Back, Op::Past] {
            self.act(op);
        }
        for login in [B, A, B, A] {
            self.stay(login);
            if matches!(self.day.at(WIN).lock_standing(), Verdict::Pass)
                && self.day.at(WIN).route_kind() == Route::Real
            {
                return Err(format!("entries are free on {login}"));
            }
        }
        let closes = self.closes();
        let unsaid = self.said.is_empty();
        let log = self.day.exchange.log.iter();
        if log.clone().any(|line| line == "close of nothing") {
            return Err("a close to a position that is not there".to_owned());
        }
        if self.prompt && log.clone().any(|line| line.contains("refused over")) && !self.out {
            return Err("sent for an account not logged in".to_owned());
        }
        let spent = self.lost;
        match self.fired {
            None => return Err("the lock never fired".to_owned()),
            Some(None) if closes != (0, 0) || unsaid => {
                return Err(format!("fired on nobody, {closes:?}"));
            }
            Some(Some(A)) if closes.1 > 0 => return Err(format!("A's closed B: {closes:?}")),
            Some(Some(B)) if closes.0 > 0 => return Err(format!("B's closed A: {closes:?}")),
            Some(Some(login)) => match closes.0 + closes.1 {
                1 => {}
                0 if spent && !unsaid => {}
                0 => return Err(format!("the one close is lost on {login}")),
                _ => return Err(format!("sent more than once on {login}: {closes:?}")),
            },
            Some(None) => {}
        }
        // What is open is always his to close by hand.
        self.stay(B);
        let before = self.closes().1;
        if self.day.at(WIN).route_kind() != Route::Real {
            return Err("B's position is out of view".to_owned());
        }
        let refused = self.day.at(WIN).flatten();
        self.second();
        self.second();
        if self.closes().1 != before + 1 {
            return Err(format!("Flatten on B did not go: {refused:?}"));
        }
        self.stay(A);
        if self.closes().0 == 0 {
            let _ = self.day.at(WIN).flatten();
            self.second();
            self.second();
        }
        self.day.exchange.fill_all();
        for _ in 0..4 {
            self.second();
            self.day.exchange.fill_all();
        }
        let (net, crossed) = (self.day.exchange.net, &self.day.exchange.crossed);
        if net != 0 || !crossed.is_empty() {
            return Err(format!("A ends {net}, {crossed:?}"));
        }
        Ok(())
    }
}

fn every_sequence(start: &[Op]) {
    let (mut wrong, mut cases) = (Vec::new(), 0);
    for number in 0..2 * OPS.len().pow(3) {
        let mut ops = start.to_vec();
        ops.extend((0..3).map(|place| OPS[number / OPS.len().pow(place) % OPS.len()]));
        cases += 1;
        let mut world = World::new(number >= OPS.len().pow(3));
        if let Err(why) = world.judge(&ops) {
            wrong.push(format!(
                "{ops:?}, prompt {}: {why}\n   fired {:?}, said {:#?}\n   did {:?}",
                world.prompt, world.fired, world.said, world.day.exchange.log
            ));
        }
    }
    let mut kinds = std::collections::BTreeMap::<String, Vec<&String>>::new();
    for why in &wrong {
        let kind = why.split(": ").nth(1).unwrap_or_default().chars().take(24);
        kinds.entry(kind.collect()).or_default().push(why);
    }
    let shown: Vec<String> = (kinds.iter())
        .map(|(kind, all)| {
            let some: Vec<_> = all.iter().take(5).map(|why| why.as_str()).collect();
            format!("== {} {kind}\n{}", all.len(), some.join("\n"))
        })
        .collect();
    assert!(
        wrong.is_empty(),
        "{} of {cases}:\n{}",
        wrong.len(),
        shown.join("\n")
    );
}

#[test]
fn every_sequence_before_the_lock_fires() {
    every_sequence(&[]);
}

#[test]
fn every_sequence_after_it_fired_without_a_link() {
    every_sequence(&[Op::Lost, Op::Past]);
}

#[test]
fn every_sequence_after_it_fired_in_a_long_outage() {
    every_sequence(&[Op::LostLong, Op::Past]);
}

#[test]
fn every_sequence_after_its_close_went_out() {
    every_sequence(&[Op::Past]);
}

/// Back on its account the terminal lists nothing for a while: the close that
/// is due waits for the position, and is not taken as done.
#[test]
fn a_terminal_that_lists_nothing_at_first_does_not_lose_the_close() {
    for hidden in [0, 1, 3, 6, 9] {
        for ops in [
            vec![Op::Lost, Op::Past, Op::Back],
            vec![Op::Lost, Op::Past, Op::LogIn(B), Op::Back],
            vec![Op::Past, Op::LogIn(B)],
        ] {
            let mut world = World::new(false);
            world.day.exchange.hidden = false;
            for op in &ops[..ops.len() - 1] {
                world.act(*op);
            }
            world.day.exchange.hidden = hidden > 0;
            world.act(ops[ops.len() - 1]);
            world.act(Op::LogIn(A));
            for _ in 1..hidden {
                world.second();
            }
            world.day.exchange.hidden = false;
            for _ in 0..15 {
                world.second();
            }
            let log = &world.day.exchange.log;
            let closes = log
                .iter()
                .filter(|line| line.starts_with("close -"))
                .count();
            assert_eq!(closes, 1, "{hidden} s, {ops:?}: {log:?}\n{:#?}", world.said);
        }
    }
}
