//! The kill switch quantick keeps over a restart: what is written, when, and
//! what a session built on the file does.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;

use quantick_test_support::ScratchDir;

use super::*;

const LOGIN: u64 = 51_234_567;
const FILE: &str = "plugin-kill-switch.halt";

/// One run of quantick over the halt file at `file`, its broker routes offered.
struct Run {
    session: BrokerSession,
    host: Host,
    wiring: Rc<RefCell<Wiring>>,
}

impl Run {
    fn over(file: &Path) -> Self {
        let (session, wiring) = session(Some(TradeMode::Demo), None);
        Self {
            session: session.kept_halt(file.to_owned()),
            host: Host::new(LIVE),
            wiring,
        }
    }

    fn frame(&mut self) {
        self.host.now_ms += 16;
        self.session.frame(&mut self.host);
    }

    fn script(&self) -> Rc<RefCell<Script>> {
        self.wiring.borrow().script.clone().expect("built")
    }

    /// The venue is built before the press, as once the list opened.
    fn build(&mut self) {
        self.session.press(&mut self.host, RoutePress::OpenList);
        assert_eq!(self.wiring.borrow().built, 1);
    }

    fn kill(&mut self, on: bool) -> Result<(), Refusal> {
        self.session.kill(&mut self.host, on, Actor::Trader)
    }

    fn tripped(&self) -> bool {
        self.session.read(&self.host).kill.tripped
    }

    fn notice(&self) -> String {
        let view = &self.host.tabs.accounts[&1];
        let notice = self.session.kill_notice(view, &[view]);
        notice.map_or_else(String::new, |notice| notice.sentence)
    }
}

fn accounts(file: &Path) -> Vec<u64> {
    let text = std::fs::read_to_string(file).expect("on the disk");
    let value: toml::Value = toml::from_str(&text).expect("reads");
    let accounts = value["accounts"].as_array().expect("a list");
    (accounts.iter())
        .map(|one| u64::try_from(one["login"].as_integer().unwrap()).unwrap())
        .collect()
}

#[test]
fn a_press_is_on_the_disk_before_the_venue_hears_of_it() {
    let dir = ScratchDir::new("kept-halt");
    let file = dir.path().join(FILE);
    let mut run = Run::over(&file);
    run.build();
    run.script().borrow_mut().read_at_halt = Some(file.clone());

    run.kill(true).expect("pressed");

    let seen = run.script().borrow().text_at_halt.clone();
    let seen = seen.expect("written before the press reached the venue");
    assert!(seen.contains(&LOGIN.to_string()), "{seen}");
    assert_eq!(accounts(&file), [LOGIN]);
}

#[test]
fn the_next_run_holds_it_says_so_and_presses_nothing() {
    let dir = ScratchDir::new("kept-halt");
    let file = dir.path().join(FILE);
    let mut first = Run::over(&file);
    first.build();
    first.kill(true).expect("pressed");
    // The process dies: nothing is wound down.
    drop(first);

    let mut next = Run::over(&file);
    assert!(next.tripped(), "on before any frame");
    next.build();
    next.frame();

    let script = next.script();
    let script = script.borrow();
    assert_eq!((script.halts, script.flattens), (0, 0), "sends nothing");
    let held = script.halt_kept.as_ref().expect("held");
    assert_eq!(
        held.iter().map(|one| one.login).collect::<Vec<_>>(),
        [LOGIN]
    );
    assert!(next.notice().contains("earlier run"), "{}", next.notice());
    let toasts = &next.host.toasts;
    assert_eq!(
        toasts
            .iter()
            .filter(|said| said.contains("earlier run"))
            .count(),
        1,
        "{toasts:?}"
    );
}

#[test]
fn a_missing_file_is_no_halt() {
    let dir = ScratchDir::new("kept-halt");
    let mut run = Run::over(&dir.path().join(FILE));
    run.build();
    run.frame();

    assert!(!run.tripped());
    assert_eq!(run.script().borrow().halt_kept, None);
    assert!(!dir.path().join(FILE).exists());
}

#[test]
fn a_damaged_file_blocks_entries_says_why_and_is_not_written_over() {
    let dir = ScratchDir::new("kept-halt");
    let file = dir.path().join(FILE);
    for (damage, why) in [
        ("accounts = [", "could not be read"),
        ("version = 2\naccounts = []\n", "its version is 2"),
        ("", "could not be read"),
    ] {
        std::fs::write(&file, damage).unwrap();
        let mut run = Run::over(&file);
        run.build();
        run.frame();

        assert!(run.tripped(), "{why}");
        // For no account by name, so the venue holds every one.
        assert_eq!(run.script().borrow().halt_kept, Some(Vec::new()), "{why}");
        assert!(run.notice().contains(why), "{}", run.notice());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), damage, "{why}");
        run.kill(false).expect("the trader clears it");
        assert!(!file.exists() && !run.tripped(), "{why}");
    }
}

#[test]
fn a_clear_removes_the_file_and_the_next_run_is_free() {
    let dir = ScratchDir::new("kept-halt");
    let file = dir.path().join(FILE);
    let mut run = Run::over(&file);
    run.build();
    run.kill(true).expect("pressed");
    assert_eq!(
        run.session.kill(&mut run.host, false, Actor::Agent),
        Err(Refusal::AgentCannotClearKill)
    );
    assert!(file.exists(), "an agent clears nothing");

    run.kill(false).expect("cleared");
    run.frame();

    assert!(!file.exists() && !run.tripped());
    assert!(!Run::over(&file).tripped());
}

#[test]
fn a_file_that_cannot_be_removed_leaves_the_switch_on() {
    let dir = ScratchDir::new("kept-halt");
    let file = dir.path().join(FILE);
    let mut run = Run::over(&file);
    run.build();
    run.kill(true).expect("pressed");
    std::fs::remove_file(&file).unwrap();
    // A folder in its place: no file removal takes it.
    std::fs::create_dir(&file).unwrap();

    assert_eq!(run.kill(false), Err(Refusal::HaltFileKept));
    assert!(run.tripped());
    assert!(
        run.session.read(&run.host).kill.broker.unwrap().halted,
        "the venue was not asked to clear"
    );
}

#[test]
fn a_write_that_fails_stops_no_kill_and_is_said() {
    let dir = ScratchDir::new("kept-halt");
    // A file where its folder should be.
    std::fs::write(dir.path().join("taken"), "").unwrap();
    let mut run = Run::over(&dir.path().join("taken").join(FILE));
    run.build();
    run.host.toasts.clear();
    run.kill(true).expect("pressed all the same");
    run.frame();

    assert_eq!(run.script().borrow().halts, 1);
    assert!(run.notice().contains("NOT SAVED"), "{}", run.notice());
    let toasts = &run.host.toasts;
    assert_eq!(
        toasts
            .iter()
            .filter(|said| said.contains("NOT SAVED"))
            .count(),
        1,
        "said once, not every frame: {toasts:?}"
    );
    let broker = run.session.read(&run.host).kill.broker.unwrap();
    assert_eq!(broker.durable, Some(false));
}

#[test]
fn an_account_named_after_the_press_is_written_when_it_is() {
    let dir = ScratchDir::new("kept-halt");
    let file = dir.path().join(FILE);
    let mut run = Run::over(&file);
    run.build();
    let script = run.script();
    script.borrow_mut().logged_out = true;
    run.frame();
    let mut run_without = Run::over(&dir.path().join("owed.halt"));
    // No venue yet, so no account: the press is still on the disk.
    run_without.host.source = SourceFacts::default();
    run_without.kill(true).expect("pressed");
    assert_eq!(accounts(&dir.path().join("owed.halt")), [0_u64; 0]);

    run.kill(true).expect("pressed");
    // The venue says whom it is for only now.
    script.borrow_mut().halted_on = vec![account(LOGIN), account(7)];
    run.frame();

    assert_eq!(accounts(&file), [LOGIN, 7]);
}

fn account(login: u64) -> HaltedAccount {
    HaltedAccount {
        login,
        server: "XPMT5-PRD".to_owned(),
        trade_mode: quantick_trading::TradeMode::Unknown,
    }
}
