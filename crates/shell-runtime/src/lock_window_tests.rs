use quantick_control::error::ControlError;
use quantick_control_handlers::notify::Attention;
use quantick_control_wire::notify::AgentPopup;
use quantick_paper::trading_lock::store::{HostedLock, beside, save_rules};
use quantick_paper::trading_lock::{LockMode, LockRulesState, Preset};
use quantick_test_support::ScratchDir;

use super::*;
use crate::hand_calls::HandResult;

/// How the window answers a rule change.
#[derive(Clone, Copy, Debug, PartialEq)]
enum App {
    Takes,
    Refuses,
    /// It takes the change, and its answer is lost.
    Loses,
    /// There is no control access to sign a call with.
    CannotSign,
}

struct Window {
    app: App,
    window: LockWindow,
    lock: LockHandle,
    calls: usize,
    toasts: Vec<String>,
}

impl Window {
    /// Over a rules file in `dir` that does not read and a copy of the Standard
    /// rules, with the window open on them.
    fn over(dir: &ScratchDir, app: App) -> Self {
        let rules = dir.join("trading-lock.toml");
        let standard = Preset::Standard.rules(LockMode::Refuse);
        save_rules(&beside(&rules, "last-good"), &standard).expect("saved");
        dir.write("trading-lock.toml", "[max_size]\nenabled = \"yes\"\n");
        let hosted = HostedLock::open(rules, dir.join("day.toml"));
        let mut window = Self {
            app,
            window: LockWindow::default(),
            lock: hosted.handle.clone(),
            calls: 0,
            toasts: Vec::new(),
        };
        open(&mut window);
        window
    }

    fn form(&mut self) -> &mut RulesForm {
        self.window.form.as_mut().expect("open")
    }
}

impl Hand for Window {
    fn invoke(&mut self, call: Invoke) -> HandResult {
        assert_ne!(self.app, App::CannotSign, "no call goes");
        self.calls += 1;
        if self.app != App::Refuses {
            let rules = call.input.get("rules").cloned();
            match rules {
                Some(rules) => self.lock.set_rules(serde_json::from_value(rules).unwrap()),
                None => self.lock.restore_last_good(Actor::Trader),
            }
            .expect("the lock takes it");
        }
        match self.app {
            App::Takes => Ok(serde_json::Value::Null),
            _ => Err(ControlError::invalid_request("no trace")),
        }
    }
}

impl Lend<LockWindow> for Window {
    fn lend(&mut self) -> RulesDesk<'_> {
        RulesDesk {
            window: &mut self.window,
            lock: self.lock.clone(),
            signs: self.app != App::CannotSign,
        }
    }
}

impl Attention for &mut Window {
    fn show_popup(&mut self, _: AgentPopup) {}
    fn show_toast(&mut self, message: String) {
        self.toasts.push(message);
    }
    fn sound_alert(&mut self) -> Option<String> {
        None
    }
}

impl Lend<Notify> for Window {
    fn lend(&mut self) -> Box<dyn Attention + '_> {
        Box::new(self)
    }
}

const EVERY: [App; 4] = [App::Takes, App::Refuses, App::Loses, App::CannotSign];

#[test]
fn save_closes_the_window_once_the_rules_are_taken() {
    for app in EVERY {
        let dir = ScratchDir::new("lock-window-save");
        let mut window = Window::over(&dir, app);
        *window.form().text_mut("max_size.contracts") = "7".to_owned();
        settle(&mut window, false);
        assert_eq!(window.calls, 0, "{app:?}: nothing was pressed");
        settle(&mut window, true);

        let kept = window.lock.report().wanted().max_size.contracts == 7.into();
        assert_eq!(kept, app != App::Refuses, "{app:?}");
        assert_eq!(window.calls, usize::from(app != App::CannotSign), "{app:?}");
        let open = matches!(app, App::Refuses | App::Loses);
        assert_eq!(window.window.form.is_some(), open, "{app:?}");
        if app == App::Refuses {
            assert_eq!(
                window.form().text_mut("max_size.contracts"),
                "7",
                "as typed"
            );
            let why = window.form().error.clone().unwrap_or_default();
            assert!(why.contains("no trace"), "{why}");
        }
    }
}

#[test]
fn restore_puts_the_last_rules_in_the_open_draft_or_says_why_not() {
    for app in EVERY {
        let dir = ScratchDir::new("lock-window-restore");
        let mut window = Window::over(&dir, app);
        *window.form().text_mut("max_size.contracts") = "7".to_owned();
        restore(&mut window);

        let refused = app == App::Refuses;
        let read = window.lock.rules_file() == LockRulesState::Read;
        assert_eq!(read, !refused, "{app:?}");
        let typed = window.form().text_mut("max_size.contracts").clone();
        assert_eq!(typed, if refused { "7" } else { "2" }, "{app:?}");
        let why = window.window.restore_refused.clone();
        assert_eq!(why.is_some(), refused, "{app:?}");
        let toasts: &[&str] = if app == App::Loses {
            &[RESTORE_UNREAD]
        } else {
            &[]
        };
        assert_eq!(window.toasts, toasts, "{app:?}");
        // The refusal is past once the draft is edited.
        window.form().touched();
        settle(&mut window, false);
        assert_eq!(window.window.restore_refused, None, "{app:?}");
    }
}

#[test]
fn a_refused_lock_now_is_toasted_once_and_keeps_the_draft() {
    let dir = ScratchDir::new("lock-window-now");
    let mut window = Window::over(&dir, App::Refuses);
    window.form().lock_now = true;
    settle(&mut window, false);
    settle(&mut window, false);
    assert_eq!((window.calls, window.toasts.len()), (1, 1));
    assert!(window.window.form.is_some());
}
