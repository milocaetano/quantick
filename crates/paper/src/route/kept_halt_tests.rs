//! The kill switch quantick keeps over a restart: what is written, when, and
//! what a session built on the file does.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;

use crate::scratch::ScratchDir;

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

    fn kill_notice(&self) -> KillNotice {
        let view = &self.host.tabs.accounts[&1];
        self.session.kill_notice(view, &[view]).expect("on")
    }

    fn notice(&self) -> String {
        self.kill_notice().sentence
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
fn the_kill_leaves_first_and_the_file_is_written_in_the_same_call() {
    let dir = ScratchDir::new("kept-halt");
    let file = dir.path().join(FILE);
    let mut run = Run::over(&file);
    run.build();
    run.script().borrow_mut().read_at_halt = Some(file.clone());

    run.kill(true).expect("pressed");

    let script = run.script();
    let seen = (script.borrow().halts, script.borrow().text_at_halt.clone());
    assert_eq!(seen, (1, None), "no write stands before the kill");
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
fn a_press_that_named_no_account_is_for_every_one_until_it_does() {
    let dir = ScratchDir::new("kept-halt");
    let file = dir.path().join(FILE);
    std::fs::write(&file, kept(&[7])).unwrap();
    let mut run = Run::over(&file);
    run.build();
    let script = run.script();
    script.borrow_mut().logged_out = true;
    run.frame();

    run.kill(true).expect("pressed");
    assert!(every(&file), "the account not named yet is held too");
    assert_eq!(accounts(&file), [7]);
    let mut next = Run::over(&file);
    next.build();
    assert_eq!(next.script().borrow().halt_kept, Some(Vec::new()));

    // The plugin names its account and makes the press it owed.
    script.borrow_mut().halted_on = vec![account(7), account(LOGIN)];
    script.borrow_mut().logged_out = false;
    run.frame();
    assert!(!every(&file));
    assert_eq!(accounts(&file), [7, LOGIN]);
}

#[test]
fn a_file_for_every_account_is_never_narrowed_by_a_press() {
    let dir = ScratchDir::new("kept-halt");
    let file = dir.path().join(FILE);
    std::fs::write(&file, kept(&[])).unwrap();
    let mut run = Run::over(&file);
    run.build();
    run.script().borrow_mut().halted_on = vec![account(LOGIN)];
    run.kill(true).expect("pressed");
    run.frame();

    assert!(every(&file));
    assert_eq!(accounts(&file), [LOGIN]);
    run.kill(false).expect("cleared");
    assert!(!file.exists());
}

#[test]
fn two_runs_share_the_file_and_each_clear_takes_its_own() {
    let dir = ScratchDir::new("kept-halt");
    let file = dir.path().join(FILE);
    let mut runs = [(Run::over(&file), 1), (Run::over(&file), 2)];
    for (run, login) in &mut runs {
        run.build();
        run.script().borrow_mut().login = Some(*login);
        run.frame();
        run.kill(true).expect("pressed");
    }
    assert_eq!(accounts(&file), [1, 2]);

    let [(mut first, _), (mut second, _)] = runs;
    second.kill(false).expect("cleared");
    assert_eq!(accounts(&file), [1]);
    assert!(
        second
            .host
            .toasts
            .iter()
            .any(|said| said.contains("another run")),
        "{:?}",
        second.host.toasts
    );
    first.kill(false).expect("cleared");
    assert!(!file.exists());
}

#[test]
fn a_restored_halt_says_what_is_open_is_not_being_closed_until_a_press() {
    let dir = ScratchDir::new("kept-halt");
    let file = dir.path().join(FILE);
    std::fs::write(&file, kept(&[LOGIN])).unwrap();
    let mut run = Run::over(&file);
    run.build();
    let script = run.script();
    script.borrow_mut().halted_on = vec![account(LOGIN)];
    script.borrow_mut().kill.held_here = true;
    run.frame();
    let flat = run.kill_notice();
    assert_eq!(flat.state, KillState::NothingOpen, "{}", flat.sentence);
    assert_eq!(flat.row.unwrap().state, RowState::Enabled);

    script.borrow_mut().kill.open_elsewhere = true;
    run.frame();
    let open = run.kill_notice();
    assert_eq!(open.state, KillState::LeftOpen, "{}", open.sentence);
    assert!(open.sentence.contains("nothing is closing it"));
    assert_eq!(open.row.unwrap().state, RowState::Enabled);

    script.borrow_mut().link = Some(LinkState::NeverConnected);
    run.frame();
    let away = run.kill_notice().row.unwrap();
    let way = away.subs.iter().any(|sub| sub.contains("never starts"));
    assert!(
        way && away.subs.iter().any(|sub| sub.contains(FILE)),
        "{away:?}"
    );

    script.borrow_mut().link = None;
    run.kill(true).expect("pressed");
    run.frame();
    let pressed = run.kill_notice();
    assert_eq!(pressed.state, KillState::Closing, "{}", pressed.sentence);
    assert_eq!(pressed.row.unwrap().state, RowState::Off);
}

#[test]
fn a_write_that_failed_is_tried_again_and_its_words_go_when_saved() {
    let dir = ScratchDir::new("kept-halt");
    let taken = dir.path().join("taken");
    std::fs::write(&taken, "").unwrap();
    let file = taken.join(FILE);
    let mut run = Run::over(&file);
    run.build();
    run.kill(true).expect("pressed");
    std::fs::remove_file(&taken).unwrap();

    run.frame();
    assert!(!file.exists(), "on a calm timer, not every frame");
    run.host.now_ms += 5_000;
    run.frame();

    assert_eq!(accounts(&file), [LOGIN]);
    assert!(!run.notice().contains("NOT SAVED"), "{}", run.notice());
    let broker = run.session.read(&run.host).kill.broker.unwrap();
    assert_eq!(broker.durable, Some(true));
}

fn kept(logins: &[u64]) -> String {
    let rows: String = (logins.iter())
        .map(|login| format!("[[accounts]]\nlogin = {login}\nserver = \"XPMT5-PRD\"\n"))
        .collect();
    let empty = if logins.is_empty() {
        "accounts = []\n"
    } else {
        ""
    };
    format!("version = 1\n{empty}{rows}")
}

/// Whether the file holds the switch for every account.
fn every(file: &Path) -> bool {
    let text = std::fs::read_to_string(file).expect("on the disk");
    let value: toml::Value = toml::from_str(&text).expect("reads");
    value["unnamed"].as_bool().expect("said")
}

fn account(login: u64) -> HaltedAccount {
    HaltedAccount {
        login,
        server: "XPMT5-PRD".to_owned(),
        trade_mode: quantick_trading::TradeMode::Unknown,
    }
}
