//! The kill switch over a restart, through the route the app drives: the
//! session, the plugin connector, the reference plugin in a process of its own
//! and a temporary data folder.

use quantick_paper::PaperAccount;
use quantick_paper::account::{AccountEnv, TicketForm};
use quantick_paper::route::{
    AccountsPort, Actor, BrokerSession, KillNotice, Route, RouteHost, RoutePress, RouteRequest,
    RowState, SourceFacts,
};

use super::*;

const FILE: &str = "plugin-kill-switch.halt";

/// What outlives a run of quantick: its data folder, and the broker.
struct Home {
    dir: ScratchDir,
    broker: FakeBroker,
    clock: Arc<AtomicI64>,
}

impl Home {
    fn new() -> Self {
        Self {
            dir: ScratchDir::new("plugin-halt"),
            broker: FakeBroker::start().unwrap(),
            clock: Arc::new(AtomicI64::new(NOW)),
        }
    }

    fn settings(&self) -> Value {
        json!({
            "enabled": true, "treat_as_real": false, "price_check": false,
            "config": self.dir.write("plugin.json", &json!({"broker": self.broker.port()}).to_string()),
            "symbols": {CHART: {"symbol": "WINZ26", "tick": "5"}}
        })
    }

    /// Start quantick: the plugin up, the account read, the broker route armed.
    fn start(&self) -> Run {
        let connector = connector(&self.dir, "reference", self.settings(), &self.clock);
        let session = BrokerSession::new(Box::new(connector), false);
        let mut account = PaperAccount::with_trades_dir(self.dir.join("trades"));
        account.set_symbol(CHART);
        let mut run = Run {
            session: session.kept_halt(self.dir.join(FILE)),
            host: Host {
                account,
                clock: Arc::clone(&self.clock),
                toasts: Vec::new(),
            },
        };
        run.session.press(&mut run.host, RoutePress::OpenList);
        run.until("the account", |run| {
            let armed = RouteRequest::new(Route::Demo, Actor::Trader, None);
            run.session.request(&mut run.host, armed).is_ok()
        });
        run.until("the state", |run| {
            run.venue().is_some_and(|venue| venue.is_read())
        });
        run
    }

    fn placed(&mut self) -> usize {
        let requests = self.broker.requests_received();
        let places = |request: &&BrokerRequest| matches!(request, BrokerRequest::Place(_));
        requests.iter().filter(places).count()
    }

    fn sent(&mut self) -> usize {
        self.broker.requests_received().len()
    }
}

struct Host {
    account: PaperAccount,
    clock: Arc<AtomicI64>,
    toasts: Vec<String>,
}

impl AccountsPort for Host {
    fn active_tab(&self) -> u64 {
        1
    }
    fn account(&self, _key: u64) -> Option<&PaperAccount> {
        Some(&self.account)
    }
    fn account_mut(&mut self, _key: u64) -> Option<&mut PaperAccount> {
        Some(&mut self.account)
    }
    fn tabs(&self) -> Vec<u64> {
        vec![1]
    }
}

impl RouteHost for Host {
    fn source(&self) -> SourceFacts {
        SourceFacts {
            broker_enabled: true,
            source_routes: true,
            replay: false,
        }
    }
    fn now_ms(&self) -> i64 {
        self.clock.load(Ordering::Relaxed)
    }
    fn ticket_quantity(&self) -> Option<Decimal> {
        None
    }
    fn toast(&mut self, text: String) {
        self.toasts.push(text);
    }
}

struct Run {
    session: BrokerSession,
    host: Host,
}

impl Run {
    fn frame(&mut self) {
        self.host.clock.fetch_add(20, Ordering::Relaxed);
        self.session.frame(&mut self.host);
    }

    fn frames(&mut self, count: u32) {
        for _ in 0..count {
            self.frame();
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn until(&mut self, what: &str, mut ready: impl FnMut(&mut Self) -> bool) {
        let deadline = Instant::now() + PATIENCE;
        while !ready(self) {
            assert!(Instant::now() < deadline, "{what} never came");
            self.frames(1);
        }
    }

    fn venue(&self) -> Option<&dyn BrokerVenue> {
        self.host.account.broker()
    }

    /// A market buy from the chart, and what the venue answered at once.
    fn buy(&mut self) -> Vec<VenueEvent> {
        let env = AccountEnv {
            ruler_levels: None,
            form: TicketForm {
                quantity: Ok(Decimal::ONE),
                offsets: Some((None, None)),
            },
        };
        let account = &mut self.host.account;
        account
            .market_events(Side::Buy, Decimal::from(100), Bracket::none(), &env)
            .unwrap_or_default()
    }

    fn refused(events: &[VenueEvent]) -> bool {
        events.contains(&VenueEvent::Rejected(RejectReason::KillHalted))
    }

    fn kill(&mut self, on: bool) {
        (self.session.kill(&mut self.host, on, Actor::Trader)).expect("by the trader's hand");
    }

    fn tripped(&self) -> bool {
        self.session.read(&self.host).kill.tripped
    }

    fn notice(&self) -> KillNotice {
        let view = &self.host.account;
        self.session.kill_notice(view, &[view]).expect("on")
    }
}

#[test]
fn a_kill_stands_after_a_restart_sends_nothing_lets_exits_go_and_clears_for_good() {
    let mut home = Home::new();
    let mut first = home.start();
    first.buy();
    first.until("the order", |run| {
        run.venue().is_some_and(|venue| venue.in_flight() > 0)
    });
    let deadline = Instant::now() + PATIENCE;
    while home.placed() < 1 {
        assert!(Instant::now() < deadline, "the entry never came");
        first.frames(1);
    }
    first.kill(true);
    assert!(home.dir.join(FILE).exists(), "on the disk with the press");
    first.frames(40);
    // Quantick dies: nothing more is written.
    drop(first);

    let sent = home.sent();
    let mut next = home.start();
    next.frames(60);
    assert!(next.tripped());
    assert_eq!(home.sent(), sent, "nothing is sent at start");
    assert!(Run::refused(&next.buy()));
    let kill = next.session.read(&next.host).kill.broker.expect("built");
    assert!(
        kill.halted && kill.held_here && kill.durable == Some(true),
        "{kill:?}"
    );
    assert!((next.host.toasts.iter()).any(|said| said.contains("earlier run")));

    next.kill(false);
    next.frames(5);
    assert!(!home.dir.join(FILE).exists() && !next.tripped());
    assert!(!Run::refused(&next.buy()));
    drop(next);
    assert!(!home.start().tripped());
}

#[test]
fn a_restored_halt_lets_an_exit_go() {
    let mut home = Home::new();
    let mut first = home.start();
    first.buy();
    let deadline = Instant::now() + PATIENCE;
    while home.placed() < 1 {
        assert!(Instant::now() < deadline, "the entry never came");
        first.frames(1);
    }
    drop(first);
    let kept = "version = 1\n[[accounts]]\nlogin = 100200\nserver = \"example-server\"\n";
    std::fs::write(home.dir.join(FILE), kept).unwrap();
    // The entry filled while quantick was closed.
    let id = home
        .broker
        .requests_received()
        .into_iter()
        .find_map(|one| match one {
            BrokerRequest::Place(id) => id,
            _ => None,
        });
    home.broker
        .fill(&id.expect("sent"), Decimal::ONE, Decimal::from(100));

    let mut next = home.start();
    next.until("the position", |run| {
        run.venue().is_some_and(|venue| venue.position().is_some())
    });
    next.frames(5);
    assert!(next.tripped());
    assert!(Run::refused(&next.buy()), "the halt stands");
    let notice = next.notice();
    assert!(
        notice.sentence.contains("nothing is closing it"),
        "{}",
        notice.sentence
    );
    assert_eq!(notice.row.expect("on").state, RowState::Enabled);
    let sent = home.sent();
    next.host.account.flatten_by_hand();
    let deadline = Instant::now() + PATIENCE;
    while home.sent() == sent {
        assert!(Instant::now() < deadline, "the flatten never came");
        next.frames(1);
    }
}

#[test]
fn a_kept_halt_holds_the_accounts_it_names_and_no_other() {
    let account =
        |login: u64| format!("[[accounts]]\nlogin = {login}\nserver = \"example-server\"\n");
    // The reference plugin's broker names login 100200.
    for (accounts, held) in [(account(7), false), (account(7) + &account(100_200), true)] {
        let home = Home::new();
        std::fs::write(home.dir.join(FILE), format!("version = 1\n{accounts}")).unwrap();
        let mut run = home.start();
        assert!(run.tripped(), "{held}");
        assert_eq!(Run::refused(&run.buy()), held, "{accounts}");
        assert!(home.dir.join(FILE).exists(), "only a clear removes it");
        if held {
            continue;
        }
        // Another account's: cleared from here, with no file edited.
        let row = run.notice().row.expect("on");
        assert_eq!(row.state, RowState::Enabled, "{row:?}");
        assert!(
            row.subs.iter().any(|sub| sub.contains("account 7")),
            "{row:?}"
        );
        run.kill(false);
        run.frames(5);
        assert!(!home.dir.join(FILE).exists() && !run.tripped());
    }
}
