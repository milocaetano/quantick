use super::*;
use crate::Model as _;

#[test]
fn dock_intents_delegate_to_the_workspace_owner() {
    let mut state = State::default();
    let mut owner = Dock::new();
    let steps = [
        Intent::OpenTab(DockTab::Trading),
        Intent::ToggleVisible,
        Intent::Restore {
            visible: false,
            tab: Some(DockTab::Trades),
        },
        Intent::OpenTab(DockTab::Session),
        Intent::Select(DockTab::Session),
        Intent::Select(DockTab::Trading),
        Intent::Select(DockTab::Trades),
        Intent::RememberWidth {
            tab: DockTab::Trading,
            width: 500.0,
        },
        Intent::RememberWidth {
            tab: DockTab::Trades,
            width: 10.0,
        },
        Intent::RememberWidth {
            tab: DockTab::Session,
            width: 300.0,
        },
        Intent::Collapse,
    ];
    for intent in steps {
        match intent {
            Intent::ToggleVisible => owner.toggle_visible(),
            Intent::Restore { visible, tab } => owner.restore(visible, tab),
            Intent::OpenTab(tab) => owner.open_tab(tab),
            Intent::Collapse => owner.collapse(),
            Intent::Select(tab) => owner.select(tab),
            Intent::RememberWidth { tab, width } => owner.remember_width(tab, width),
        }
        Model::update(&mut state, intent);
        assert_eq!(state.visible(), owner.visible());
        assert_eq!(state.tab(), owner.tab());
        for tab in DockTab::ALL {
            assert_eq!(state.width(tab), owner.width(tab));
        }
    }
}

#[test]
fn paper_passes_merge_flags_and_keep_the_first_value() {
    let mut first = PaperPanelEffects {
        open_alerts: true,
        navigate_to_trade: Some((1, 2)),
        ..PaperPanelEffects::default()
    };
    first.merge(PaperPanelEffects {
        close_replay: true,
        navigate_to_trade: Some((3, 4)),
        pick_trades_dir: true,
        ..PaperPanelEffects::default()
    });
    assert_eq!(
        first,
        PaperPanelEffects {
            open_alerts: true,
            close_replay: true,
            navigate_to_trade: Some((1, 2)),
            pick_trades_dir: true,
            ..PaperPanelEffects::default()
        }
    );
}

/// Every port call, in the order the owner makes it.
#[derive(Default)]
struct PanelHost(Vec<String>);
impl PaperPanelOpen for PanelHost {
    fn apply_journal_edit(&mut self, _: &quantick_paper::report::session_edit::JournalEdit) {
        self.0.push("journal-edit".into());
    }
    fn open_replay_browser(&mut self) {
        self.0.push("replay-browser".into());
    }
}
impl PaperPanelSettle for PanelHost {
    fn close_replay(&mut self) {
        self.0.push("close-replay".into());
    }
    fn navigate_to_trade(&mut self, opened: i64, closed: i64, say_off_bars: bool) {
        let quiet = if say_off_bars { "" } else { " quietly" };
        self.0.push(format!("navigate {opened} {closed}{quiet}"));
    }
    fn open_trades_dir_picker(&mut self) {
        self.0.push("trades-picker".into());
    }
    fn share_pending(&mut self) {
        self.0.push("share-pending".into());
    }
}

#[test]
fn paper_effects_begin_then_finish_call_the_ports_in_order() {
    use quantick_paper::report::{session_edit::JournalEdit, sessions::SessionKey};
    let session = SessionKey::parse("BTCUSDT/a.csv").unwrap();
    let mut effects = PaperPanelEffects {
        close_replay: true,
        open_replay_browser: true,
        navigate_to_trade: Some((1, 2)),
        journal_edit: Some(JournalEdit::Delete { session }),
        pick_trades_dir: true,
        ..PaperPanelEffects::default()
    };
    let mut host = PanelHost::default();
    effects.begin(&mut host);
    assert_eq!(effects.journal_edit, None, "begin takes the edit");
    effects.finish(&mut host);
    assert_eq!(
        host.0,
        [
            "journal-edit",
            "replay-browser",
            "close-replay",
            "navigate 1 2",
            "trades-picker",
            "share-pending",
        ]
    );
}

#[test]
fn paper_effects_skip_unset_flags_but_always_save() {
    let mut effects = PaperPanelEffects::default();
    let mut host = PanelHost::default();
    effects.begin(&mut host);
    effects.finish(&mut host);
    assert_eq!(host.0, ["share-pending"]);
}

#[test]
fn reveal_collapsed_shows_the_dock_without_a_tab_either_way() {
    for (visible, tab) in [(false, None), (true, Some(DockTab::Trading))] {
        let mut dock = crate::Adapter::<Model, (), ()>::new((), |_| ());
        dock.restore(visible, tab);
        dock.reveal_collapsed();
        assert!(dock.visible());
        assert_eq!(dock.tab(), None);
    }
}

/// A picked row centres quietly; the jump link, when both came, says why it
/// could not.
#[test]
fn a_picked_row_centres_quietly_and_the_link_wins() {
    let quiet = PaperPanelEffects {
        centre_on_trade: Some((5, 6)),
        ..PaperPanelEffects::default()
    };
    let mut host = PanelHost::default();
    quiet.finish(&mut host);
    assert_eq!(host.0, ["navigate 5 6 quietly", "share-pending"]);
    let both = PaperPanelEffects {
        navigate_to_trade: Some((1, 2)),
        centre_on_trade: Some((5, 6)),
        ..PaperPanelEffects::default()
    };
    let mut host = PanelHost::default();
    both.finish(&mut host);
    assert_eq!(host.0, ["navigate 1 2", "share-pending"]);
}

/// Each ledger gesture lands on its own effect; only the ticket is the dock's.
#[test]
fn a_ledger_gesture_lands_on_its_effect() {
    use crate::paper_report::LedgerAction::{Centre, Navigate, OpenTicket};
    let cases = [
        (Some(Navigate(1, 2)), false, Some((1, 2)), None),
        (Some(Centre(3, 4)), false, None, Some((3, 4))),
        (Some(OpenTicket), true, None, None),
        (None, false, None, None),
    ];
    for (action, ticket, navigate, centre) in cases {
        let mut effects = PaperPanelEffects::default();
        let row = format!("{action:?}");
        assert_eq!(effects.ledger(action), ticket, "{row}");
        assert_eq!(effects.navigate_to_trade, navigate, "{row}");
        assert_eq!(effects.centre_on_trade, centre, "{row}");
    }
}
