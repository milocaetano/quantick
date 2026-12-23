use super::*;
use crate::scratch::ScratchDir;
use quantick_chart::indicator_session::{IndicatorEvent, IndicatorSource};
use quantick_indicators::{IndicatorDescriptor, InputValue};
use std::time::{Duration, SystemTime};

const WORKSPACE: WorkspaceId = WorkspaceId(7);
const TAB: u64 = 3;
const PANE: u64 = 11;

/// A pane whose worker is its views: an add allocates, an unread script shows.
#[derive(Default)]
struct FakePane {
    views: IndicatorViews,
}

impl IndicatorHost for FakePane {
    fn pane_id(&self) -> u64 {
        PANE
    }
    fn add(&mut self, source: IndicatorSource) -> SlotId {
        self.views.allocate_slot(source.kind_id())
    }
    fn remove(&mut self, slot: SlotId) {
        self.views.remove(slot);
    }
}

impl ScriptLibraryHost for FakePane {
    fn show_unloaded(&mut self, name: &str, title: String, message: String) -> SlotId {
        self.views.show_unloaded_script(name, title, message)
    }
}

/// A manager over the scripts in `dir`, its presets in `dir` too.
fn manager(dir: &ScratchDir) -> IndicatorManager {
    IndicatorManager::new(
        WORKSPACE,
        ScriptLibrary::scan_dir(dir.path()),
        &dir.join("presets.toml"),
        Instant::now(),
    )
}

fn index(manager: &IndicatorManager, name: &str) -> usize {
    manager
        .script_library
        .index_of(name)
        .expect("listed script")
}

/// A live view titled `title`, bound to `inputs`.
fn view(views: &mut IndicatorViews, title: &str, inputs: Vec<InputValue>) -> SlotId {
    let slot = views.allocate_slot("native.test");
    views.apply(IndicatorEvent::Rebuilt {
        slot,
        descriptor: IndicatorDescriptor {
            title: title.to_owned(),
            short_title: None,
            overlay: false,
            plots: Vec::new(),
            fills: Vec::new(),
            inputs: Vec::new(),
        },
        columns: Vec::new(),
        bar_paint: Vec::new(),
        rows: 0,
        inputs,
        stale: None,
    });
    slot
}

fn at(side: PaneSide, slot: SlotId) -> TabSlot {
    TabSlot {
        workspace: WORKSPACE,
        pane: PANE,
        tab: TAB,
        side,
        slot,
    }
}

#[test]
fn a_library_pick_attaches_a_read_script_shows_an_unreadable_one_and_skips_an_unlisted_one() {
    // (file, bytes or unlisted, attached, error slot, watched)
    let rows = [
        (
            "read.pine",
            Some(b"plot(close)\n".as_slice()),
            true,
            false,
            true,
        ),
        (
            "unreadable.pine",
            Some([0xff, 0xfe].as_slice()),
            false,
            true,
            false,
        ),
        ("unlisted.pine", None, false, false, false),
    ];
    for (file, bytes, attached, error_slot, watched) in rows {
        let dir = ScratchDir::new("library-pick");
        if let Some(bytes) = bytes {
            std::fs::write(dir.join(file), bytes).unwrap();
        }
        let mut manager = manager(&dir);
        let index = match bytes {
            Some(_) => index(&manager, file),
            None => manager.script_library.entries().len(),
        };
        let mut pane = FakePane::default();
        let added = manager.add_library(&mut pane, (TAB, PaneSide::Flow), index);
        let Some((slot, added)) = added else {
            assert!(
                bytes.is_none(),
                "{file}: only an unlisted index takes no slot"
            );
            assert!(pane.views.all().is_empty(), "{file}: and shows nothing");
            continue;
        };
        assert_eq!(added.attachment.is_some(), attached, "{file}: attached");
        assert_eq!(added.watch.is_some(), watched, "{file}: watched");
        let shown = pane.views.all().iter().find(|view| view.slot == slot);
        assert_eq!(
            shown.is_some_and(|view| view.error.is_some()),
            error_slot,
            "{file}: error slot"
        );
        if let Some(attachment) = added.attachment {
            assert_eq!(
                attachment.target,
                at(PaneSide::Flow, slot),
                "{file}: target"
            );
        }
    }
}

/// A listed script whose file is gone by the click still claims a slot the
/// trader can see: the read failure under the script's own title, never a
/// warning in the log and an unchanged chart.
#[test]
fn a_listed_script_whose_file_vanished_shows_an_error_slot_under_its_title() {
    let dir = ScratchDir::new("library-vanished");
    std::fs::write(dir.join("vanishing.pine"), "plot(close)\n").unwrap();
    let mut manager = manager(&dir);
    let index = index(&manager, "vanishing.pine");
    std::fs::remove_file(dir.join("vanishing.pine")).unwrap();

    let mut pane = FakePane::default();
    let (slot, added) = manager
        .add_library(&mut pane, (TAB, PaneSide::Flow), index)
        .expect("a click on a listed entry claims a slot");
    assert!(added.attachment.is_none() && added.watch.is_none());
    let [view] = pane.views.all() else {
        panic!("one slot appeared");
    };
    assert_eq!(view.slot, slot);
    assert!(view.error.is_some(), "it carries the read failure");
    assert_eq!(view.label(), "vanishing");
}

#[test]
fn an_origin_watch_records_the_file_time_when_it_is_registered_not_when_read() {
    let dir = ScratchDir::new("watch-phase");
    std::fs::write(dir.join("phase.pine"), "plot(close)\n").unwrap();
    let mut manager = manager(&dir);
    let index = index(&manager, "phase.pine");
    let (_, added) = manager
        .add_library(&mut FakePane::default(), (TAB, PaneSide::Flow), index)
        .unwrap();
    assert!(
        manager.registry.script_files().is_empty(),
        "nothing watches before the host registers the origin"
    );
    let after_read = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    std::fs::File::options()
        .write(true)
        .open(dir.join("phase.pine"))
        .unwrap()
        .set_times(std::fs::FileTimes::new().set_modified(after_read))
        .unwrap();
    manager.watch_attachment(added.watch);
    let watched = manager.registry.script_files();
    assert_eq!(watched.len(), 1);
    assert_eq!(watched[0].2, after_read, "the time seen at registration");
}

#[test]
fn a_legend_action_lands_on_the_pane_that_drew_it() {
    let dir = ScratchDir::new("legend");
    let manager = manager(&dir);
    let side = PaneSide::from_index(1);
    let mut views = IndicatorViews::default();
    let ema = view(&mut views, "EMA", vec![InputValue::Int(9)]);
    let absent = SlotId(99);
    let rows = [
        (LegendAction::OpenSettings(ema), "open"),
        (LegendAction::OpenSettings(absent), "open a vanished slot"),
        (LegendAction::SetCollapsed(true), "fold"),
        (LegendAction::ToggleHidden(ema), "hide"),
        (LegendAction::Remove(ema), "remove"),
    ];
    for (action, row) in rows {
        let mut collapsed = false;
        let outcome = manager.legend(action, &mut views, &mut collapsed, (TAB, side), PANE);
        match (row, outcome) {
            (
                "open",
                LegendOutcome::Settings(Intent::Open {
                    target,
                    title,
                    values,
                    ..
                }),
            ) => {
                assert_eq!(target, at(side, ema), "{row}");
                assert_eq!(
                    (title.as_str(), values),
                    ("EMA", vec![InputValue::Int(9)]),
                    "{row}"
                );
            }
            ("open a vanished slot", LegendOutcome::None) => {}
            ("fold", LegendOutcome::None) => assert!(collapsed, "{row}"),
            ("hide", LegendOutcome::Edit(IndicatorEdit::Hidden(target))) => {
                assert_eq!(target, at(side, ema), "{row}");
                assert!(
                    views.all()[0].hidden,
                    "{row}: the eye flips on the drawn pane"
                );
            }
            ("remove", LegendOutcome::Edit(IndicatorEdit::Remove(target))) => {
                assert_eq!(target, at(side, ema), "{row}");
            }
            (row, _) => panic!("{row}: unexpected outcome"),
        }
        assert!(collapsed == (row == "fold"), "{row}: only a fold folds");
    }
}

#[test]
fn a_launch_request_opens_the_focused_pane_before_the_flow_pane() {
    let dir = ScratchDir::new("autostart");
    let manager = manager(&dir);
    let focused_side = PaneSide::from_index(1);
    let mut focused = IndicatorViews::default();
    let mut flow = IndicatorViews::default();
    let on_focused = view(&mut focused, "focused", Vec::new());
    view(&mut flow, "flow 0", Vec::new());
    let on_flow = view(&mut flow, "flow 1", vec![InputValue::Int(2)]);
    let pick = |request| {
        manager.autostart(
            TAB,
            (focused_side, PANE, focused.all()),
            (PANE, flow.all()),
            request,
        )
    };
    let rows = [
        (
            Some(0),
            Some(at(focused_side, on_focused)),
            "the focused pane has it",
        ),
        (
            Some(1),
            Some(at(PaneSide::Flow, on_flow)),
            "only the flow pane has it",
        ),
        (Some(2), None, "no pane has it"),
        (None, None, "nothing requested"),
    ];
    for (index, opened, row) in rows {
        let intents = pick(index.map(|index| (index, SettingsTab::Style)));
        let target = intents.as_ref().map(|intents| match &intents[0] {
            Intent::Open { target, .. } => *target,
            _ => panic!("{row}: opens first"),
        });
        assert_eq!(target, opened, "{row}");
        if let Some([_, select]) = intents {
            assert!(
                matches!(select, Intent::SelectTab(SettingsTab::Style)),
                "{row}"
            );
        }
    }
    let first = |requested, open| manager.first_editable(TAB, (PANE, flow.all()), requested, open);
    assert!(
        matches!(first(true, false), Some(Intent::Open { target, .. }) if target == at(PaneSide::Flow, on_flow)),
        "the first flow view with inputs opens"
    );
    assert!(first(false, false).is_none(), "only when requested");
    assert!(first(true, true).is_none(), "never over an open dialog");
}

/// Only a JavaScript script the app saved binds by name, as its charts do: an
/// edit made outside forgets the order, and Pine never has one.
#[test]
fn only_a_javascript_script_the_app_saved_reloads_by_name() {
    let dir = ScratchDir::new("manager-by-name");
    std::fs::write(dir.join("line.js"), "indicator('x');").unwrap();
    std::fs::write(dir.join("old.pine"), "plot(close)").unwrap();
    let mut manager = manager(&dir);
    let mut pane = FakePane::default();
    let mut attach = |manager: &mut IndicatorManager, name: &str| {
        let index = index(manager, name);
        let added = manager.add_library(&mut pane, (TAB, PaneSide::Flow), index);
        added.unwrap().1.attachment.unwrap().target
    };
    let script = attach(&mut manager, "line.js");
    let pine = attach(&mut manager, "old.pine");
    assert!(!manager.reloads_by_name(script), "never saved by the app");
    for name in ["line.js", "old.pine"] {
        manager.input_orders.remember(name, Vec::new());
    }
    assert!(manager.reloads_by_name(script));
    assert!(!manager.reloads_by_name(pine));
    manager.input_orders.forget("line.js");
    assert!(!manager.reloads_by_name(script), "edited outside");
}
