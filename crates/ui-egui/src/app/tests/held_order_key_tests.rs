//! One physical press of an order key is one command, however long it is held.

use std::cell::RefCell;
use std::rc::Rc;

use quantick_paper::account::UNCLEAR_CLOSE;
use quantick_paper::fake_broker::{Script, TradeMode, broker};

use super::*;
use crate::app::menu_bar::order_keys::OrderKeys;
use crate::scratch::ScratchDir;

const SHIFT: egui::Modifiers = egui::Modifiers::SHIFT;

/// The keys that send once a press.
const ORDER_KEYS: [egui::Key; 4] = [egui::Key::B, egui::Key::S, egui::Key::R, egui::Key::F];

/// A window on the simulator, or on a fake broker account, long one contract
/// so a reversal and a flatten have something to act on.
struct Held {
    app: QuantickApp,
    ctx: egui::Context,
    script: Option<Rc<RefCell<Script>>>,
    prints: u64,
    _journal: ScratchDir,
}

impl Held {
    fn new(route: Option<TradeMode>) -> Self {
        let (mut app, _commands) = app_with_history(40);
        // One folder down, so the broker's sibling `real-trades` is this test's.
        let journal = ScratchDir::new("held-order-key");
        let trades = journal.path().join("trades");
        app.active_tab_mut().paper.redirect_history_dir(trades);
        let script = route.map(|mode| {
            let (venue, script) = broker(mode);
            app.active_tab_mut().paper.core_mut().attach_broker(venue);
            script
        });
        let ctx = egui::Context::default();
        let mut held = Self {
            app,
            ctx,
            script,
            prints: 1_000_000,
            _journal: journal,
        };
        held.print();
        held.app
            .active_tab_mut()
            .paper
            .market(quantick_engine::Side::Buy);
        held.print();
        held
    }

    fn print(&mut self) {
        super::paper_trading_tests::print(&mut self.app, &mut self.prints, "100");
    }

    fn frame(&mut self, events: Vec<egui::Event>) {
        run_frame_with_modifiers(&mut self.app, &self.ctx, events, SHIFT);
    }

    /// Every trading and window command the journal holds.
    fn journaled(&self) -> usize {
        let journal = self.app.control.control_access.as_ref().unwrap().journal();
        let events = journal.read(1, 256, 1 << 20).events;
        let named = |kind: &str| kind.starts_with("trade.") || kind.starts_with("window.");
        events.iter().filter(|e| named(e.kind.as_str())).count()
    }

    /// What reached the fake broker: entries and flattens.
    fn sent(&self) -> Option<u32> {
        let script = self.script.as_ref()?.borrow();
        Some(script.submits + script.flattens)
    }

    /// Runs `passes`, a print after each so nothing stays in flight to stop
    /// the next order; answers the commands they gave, checked at the broker.
    fn commands(&mut self, passes: impl IntoIterator<Item = Vec<egui::Event>>) -> usize {
        let (journaled, sent) = (self.journaled(), self.sent());
        for events in passes {
            self.frame(events);
            self.print();
        }
        let commands = self.journaled() - journaled;
        if let (Some(before), Some(now)) = (sent, self.sent()) {
            assert_eq!(
                (now - before) as usize,
                commands,
                "journal and broker agree"
            );
        }
        commands
    }
}

fn press(key: egui::Key) -> Vec<egui::Event> {
    vec![key_press_with(key, SHIFT)]
}

fn release(key: egui::Key) -> Vec<egui::Event> {
    vec![key_release_with(key, SHIFT)]
}

/// Nine passes of the keyboard's auto-repeat.
fn repeats(key: egui::Key) -> Vec<Vec<egui::Event>> {
    let event = egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: true,
        modifiers: SHIFT,
    };
    vec![vec![event]; 9]
}

#[test]
fn a_held_order_key_sends_once_until_it_is_pressed_again() {
    for route in [None, Some(TradeMode::Real)] {
        for key in ORDER_KEYS {
            let name = format!("{key:?} on {route:?}");
            let mut held = Held::new(route);
            held.frame(Vec::new());
            assert_eq!(held.commands([press(key)]), 1, "{name}: the press");
            assert_eq!(held.commands(repeats(key)), 0, "{name}: its repeats");
            let again = [release(key), press(key)];
            assert_eq!(held.commands(again), 1, "{name}: pressed again");
            // Released and pressed again inside one pass, and twice in one.
            let quick = [release(key), press(key)].concat();
            assert_eq!(held.commands([quick.clone()]), 1, "{name}: quickly");
            let twice = [quick.clone(), quick].concat();
            assert_eq!(held.commands([twice]), 1, "{name}: two in one pass");
            assert_eq!(held.app.surfaces.toolrail.tool(), Tool::Pointer, "{name}");
        }
    }
}

/// egui forgets the keys held down on both: the prompt takes the keyboard every
/// pass, and a window that loses the focus hears no release.
#[test]
fn a_held_order_key_stays_held_through_a_prompt_and_across_a_focus_change() {
    for key in ORDER_KEYS {
        let mut held = Held::new(Some(TradeMode::Real));
        super::script_editor_tests::ask_to_switch(&mut held.app);
        held.frame(Vec::new());
        assert_eq!(held.commands([press(key)]), 0, "{key:?}: under a prompt");
        held.frame(vec![key_press(egui::Key::Escape)]);
        assert!(!held.app.chrome.window_menu.tab_workspace.asking());
        assert_eq!(held.commands(repeats(key)), 0, "{key:?}: after the prompt");
        let again = [release(key), press(key)];
        assert_eq!(held.commands(again), 1, "{key:?}: pressed again");

        for (down, presses) in [(true, 0), (false, 1)] {
            let mut held = Held::new(Some(TradeMode::Real));
            // What the system says of the key as the focus arrives.
            held.ctx
                .add_plugin(OrderKeys::new(if down { |_| true } else { |_| false }));
            held.frame(Vec::new());
            let focus = |gained| vec![egui::Event::WindowFocused(gained)];
            assert_eq!(held.commands([focus(false), focus(true)]), 0, "{key:?}");
            let first = held.commands(repeats(key));
            assert_eq!(first, presses, "{key:?}, down before the focus: {down}");
            let again = [release(key), press(key)];
            assert_eq!(held.commands(again), 1, "{key:?}: pressed again");
        }
    }
}

/// Over a close with no answer, a held key warns once: only a new press, with
/// the warning painted, sends.
#[test]
fn a_held_key_never_answers_its_own_warning() {
    for key in [egui::Key::R, egui::Key::F] {
        let mut held = Held::new(Some(TradeMode::Real));
        let (script, sent) = (held.script.clone().unwrap(), held.sent());
        script.borrow_mut().unclear = vec!["s1-2".to_owned()];
        let presses = || std::mem::take(&mut script.borrow_mut().by_hand);
        held.frame(Vec::new());
        held.frame(press(key));
        assert_eq!(presses(), [false], "{key:?}");
        for events in repeats(key) {
            held.frame(events);
        }
        assert_eq!(presses(), Vec::<bool>::new(), "its repeats are no press");
        let shown = held.app.surfaces.toast.model_state.message();
        assert!(shown.is_some_and(|text| text.contains("again to send")));
        assert_eq!(held.sent(), sent, "{key:?}");
        let again = [release(key), press(key)].concat();
        held.frame(again.clone());
        assert_eq!(
            (presses(), held.sent()),
            (vec![true], sent.map(|sent| sent + 1))
        );
        if key == egui::Key::F {
            // The next pass comes before the warning was ever painted.
            held.frame(again.clone());
            held.frame(again);
            assert_eq!(presses(), [false, false]);
        }
    }
}

/// An Undo on screen gives way: a press that sends nothing says so at once.
#[test]
fn the_warning_is_shown_over_an_undo() {
    let mut held = Held::new(Some(TradeMode::Real));
    let script = held.script.clone().unwrap();
    script.borrow_mut().unclear = vec!["s1-2".to_owned()];
    held.frame(Vec::new());
    let now = quantick_shell_runtime::metrics::instant_now();
    let panes = vec![(1, quantick_chart_interaction::pane::PaneSide::Flow)];
    crate::surfaces::toast::note_with_undo(&mut held.app.surfaces.toast, "Deleted", now, panes);
    held.frame(press(egui::Key::F));
    let shown = held.app.surfaces.toast.model_state.message();
    assert!(
        shown.is_some_and(|text| text.ends_with(UNCLEAR_CLOSE)),
        "{shown:?}"
    );
    held.frame(release(egui::Key::F));
    held.frame(press(egui::Key::F));
    assert_eq!(script.borrow().by_hand, [false, true]);
}

/// Only what asks for another flatten takes an Undo off the screen.
#[test]
fn a_broker_notice_waits_behind_an_undo_unless_it_asks_for_a_press() {
    use quantick_trading::{RejectReason, VenueEvent, VenueNotice};
    let one = rust_decimal::Decimal::ONE;
    let beside = |covered| {
        VenueEvent::Notice(VenueNotice::ClosedBeside {
            closing: one,
            covered,
        })
    };
    for (event, covers) in [
        (VenueEvent::Notice(VenueNotice::LinkLost), false),
        (VenueEvent::Rejected(RejectReason::KillCloses), false),
        (beside(rust_decimal::Decimal::ZERO), false),
        (beside(one), true),
        (
            VenueEvent::Rejected(RejectReason::Blocked(UNCLEAR_CLOSE)),
            true,
        ),
    ] {
        let mut held = Held::new(Some(TradeMode::Real));
        held.frame(Vec::new());
        let now = quantick_shell_runtime::metrics::instant_now();
        let panes = vec![(1, quantick_chart_interaction::pane::PaneSide::Flow)];
        crate::surfaces::toast::note_with_undo(&mut held.app.surfaces.toast, "Deleted", now, panes);
        let account = held.app.active_tab_mut().paper.core_mut();
        account.handle_events(vec![event.clone()]);
        held.frame(Vec::new());
        let toast = &held.app.surfaces.toast.model_state;
        assert_eq!(toast.offers_undo(), !covers, "{event:?}");
        assert_eq!(toast.message() != Some("Deleted"), covers, "{event:?}");
    }
}

/// A key held since before the window opened or was first shown: no tool either.
#[test]
fn an_order_key_held_before_the_first_pass_sends_nothing() {
    for key in ORDER_KEYS {
        let mut held = Held::new(None);
        held.ctx.add_plugin(OrderKeys::new(|_| true));
        held.frame(Vec::new());
        run_frame_with_events(&mut held.app, &held.ctx, vec![key_press(key)]);
        assert_eq!(held.app.surfaces.toolrail.tool(), Tool::Pointer, "{key:?}");
        assert_eq!(held.commands(repeats(key)), 0, "{key:?}");
    }
}
