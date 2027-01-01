//! The registry is the only place a setting is named: a setting registered
//! in this file alone reaches the recipe, the signal, the diff and the
//! setter, an on/off one and a choice of words alike.
use super::*;
use quantick_orderflow::{HeatmapConfig, LaneView};
use quantick_workspace::workspace_recipe::DeclaredLayout;
use std::hash::DefaultHasher;

/// An on/off setting no production code names, over the view's orientation.
const UPSIDE_DOWN: PaneSetting = PaneSetting {
    id: "upside_down",
    menu: Some(MenuRow {
        label: "Upside down",
        hint: "a test switch",
        choices: &[],
    }),
    default: |_| Some(false.into()),
    read: |pane| Some(pane.view.is_inverted().into()),
    write: |pane, value| {
        let on = value.as_bool()?;
        let moved = pane.view.is_inverted() != on;
        pane.view.set_inverted(on);
        Some(moved)
    },
};
/// A choice setting no production code names, over the same orientation.
const ORIENTATION: PaneSetting = PaneSetting {
    id: "orientation",
    menu: Some(MenuRow {
        label: "Orientation",
        hint: "a test choice",
        choices: &[
            MenuChoice {
                value: "upright",
                label: "Upright",
            },
            MenuChoice {
                value: "inverted",
                label: "Upside down",
            },
        ],
    }),
    default: |_| None,
    read: |pane| {
        Some(
            if pane.view.is_inverted() {
                "inverted"
            } else {
                "upright"
            }
            .into(),
        )
    },
    write: |pane, value| {
        let on = match value.as_str()? {
            "upright" => false,
            "inverted" => true,
            _ => return None,
        };
        let moved = pane.view.is_inverted() != on;
        pane.view.set_inverted(on);
        Some(moved)
    },
};
const REGISTRY: &[PaneSetting] = &[FLIP_ON_DRAG, UPSIDE_DOWN, FOOTPRINT_STYLE];
/// The context pane of [`pair`].
const CONTEXT: usize = FLOW_PANE + 1;

fn pair() -> WorkspaceRecipe {
    WorkspaceRecipe::new_tab_arrangement(DeclaredLayout::TimeAndFlow, &[])
}

/// A pane as it opens at `index`, following the window's footprint setup.
struct Pane {
    view: PriceView,
    footprint: ChartFootprint,
    flow: Flow,
}

/// An order-flow config behind its door.
struct Flow(HeatmapConfig);

impl ConfigDoor for Flow {
    fn config(&self) -> &HeatmapConfig {
        &self.0
    }
    fn edit_config(&mut self, edit: &mut dyn FnMut(&mut HeatmapConfig)) -> bool {
        let before = self.0.clone();
        edit(&mut self.0);
        before != self.0
    }
}

/// A pane whose Tape is off, where its drag mark is a value.
fn tape_off() -> Flow {
    let mut config = HeatmapConfig::default();
    config.live_lane.restore_enabled(false);
    Flow(config)
}

fn opened(index: usize) -> Pane {
    let mut pane = Pane {
        view: PriceView::default(),
        footprint: ChartFootprint::default(),
        flow: tape_off(),
    };
    apply(
        &WorkspaceRecipe::default(),
        index,
        &mut pane.write(),
        REGISTRY,
    );
    pane
}

fn window() -> &'static FootprintConfig {
    static WINDOW: std::sync::LazyLock<FootprintConfig> =
        std::sync::LazyLock::new(FootprintConfig::default);
    &WINDOW
}

impl Pane {
    fn read(&self) -> PaneRead<'_> {
        let footprint = Some(self.footprint.resolve(window()));
        PaneRead {
            view: &self.view,
            footprint,
            lane: Some(&self.flow.0.live_lane),
        }
    }
    fn write(&mut self) -> PaneWrite<'_> {
        let footprint = Some((&mut self.footprint, window()));
        PaneWrite {
            view: &mut self.view,
            footprint,
            lane: Some(&mut self.flow),
        }
    }
    fn signal(&self) -> u64 {
        let mut hash = DefaultHasher::new();
        hash_into(self.read(), REGISTRY, &mut hash);
        hash.finish()
    }
}

/// What a reopened pane must show.
type Shows = fn(&Pane) -> bool;

/// Each row: the setting, the value set on the context pane, the word the
/// close prompt names it by, and what the reopened pane must show.
#[test]
fn a_setting_registered_alone_docks_everywhere() {
    let rows: [(&str, Value, &str, Shows); 2] = [
        ("upside_down", true.into(), "upside down", |pane| {
            pane.view.is_inverted()
        }),
        (
            "footprint_style",
            "ladder".into(),
            "footprint style",
            |pane| pane.footprint.resolve(window()).style == FootprintStyle::Ladder,
        ),
    ];
    for (id, value, word, shows) in rows {
        let mut pane = opened(CONTEXT);
        let before = pane.signal();
        assert_eq!(
            set(&mut pane.write(), id, &value, REGISTRY),
            Some(true),
            "{id}: moved"
        );
        assert_eq!(
            set(&mut pane.write(), id, &value, REGISTRY),
            Some(false),
            "{id}: again"
        );
        assert_ne!(pane.signal(), before, "{id}: the signal moved");

        let mut recipe = pair();
        capture(&mut recipe, CONTEXT, pane.read(), REGISTRY);
        let mut base = pair();
        capture(&mut base, CONTEXT, opened(CONTEXT).read(), REGISTRY);
        assert_eq!(recipe.changes_from(&base), [word], "{id}");
        let text = toml::to_string(&recipe).unwrap();
        let read: WorkspaceRecipe = toml::from_str(&text).unwrap();
        assert_eq!(read, recipe, "{id}: {text}");
        let mut reopened = opened(CONTEXT);
        apply(&read, CONTEXT, &mut reopened.write(), REGISTRY);
        assert!(shows(&reopened) && reopened.view.flips_on_drag(), "{id}");
        let mut flow = opened(FLOW_PANE);
        apply(&read, FLOW_PANE, &mut flow.write(), REGISTRY);
        assert!(!shows(&flow), "{id}: the other pane keeps its own");
    }
}

/// An unknown id, a value of the wrong kind and an owner the caller did not
/// lend each move nothing.
#[test]
fn a_setting_refuses_what_it_cannot_take() {
    let mut pane = opened(CONTEXT);
    let before = pane.signal();
    let rows: [(&str, Value); 4] = [
        ("no_such_setting", false.into()),
        ("flip_on_drag", "off".into()),
        ("footprint_style", "no_such_style".into()),
        ("footprint_style", true.into()),
    ];
    for (id, value) in rows {
        assert_eq!(
            set(&mut pane.write(), id, &value, REGISTRY),
            None,
            "{id} = {value}"
        );
    }
    let mut unlent = PaneWrite {
        view: &mut pane.view,
        footprint: None,
        lane: None,
    };
    let ladder = "ladder".into();
    assert_eq!(set(&mut unlent, "footprint_style", &ladder, REGISTRY), None);
    assert_eq!(pane.signal(), before, "nothing moved");
}

/// Captured at its default, a pane keeps no on/off setting, so a recipe that
/// never moved one writes as it did before settings; the footprint style has
/// no default and is always kept.
#[test]
fn a_pane_on_its_defaults_captures_only_what_has_no_default() {
    let mut recipe = pair();
    for index in [FLOW_PANE, CONTEXT] {
        capture(&mut recipe, index, opened(index).read(), REGISTRY);
    }
    for (index, pane) in recipe.panes.iter().enumerate() {
        let ids: Vec<&str> = pane.settings.keys().map(String::as_str).collect();
        assert_eq!(ids, ["footprint_style"], "pane {index}");
    }
}

/// A choice row reaches the menu with the word in force, and a pick of one
/// of its words applies through the same setter a switch uses.
#[test]
fn a_choice_row_shows_its_word_and_a_pick_applies() {
    let mut view = PriceView::for_pane(false);
    let state = |view: &PriceView| {
        let pane = PaneRead {
            view,
            footprint: None,
            lane: None,
        };
        let rows: Vec<_> = menu_rows(pane, &[ORIENTATION, FOOTPRINT_STYLE]).collect();
        let [(id, row, state)] = rows.as_slice() else {
            panic!("one row: {rows:?}")
        };
        assert_eq!((*id, row.choices.len()), ("orientation", 2));
        match state {
            PaneSettingValue::Picked(word) => word.clone(),
            PaneSettingValue::On(on) => panic!("a check: {on}"),
        }
    };
    assert_eq!(state(&view), "upright");
    let mut pane = PaneWrite {
        view: &mut view,
        footprint: None,
        lane: None,
    };
    let pick = |word: &str| Value::from(word);
    assert_eq!(
        set(&mut pane, "orientation", &pick("inverted"), &[ORIENTATION]),
        Some(true)
    );
    assert_eq!(
        set(&mut pane, "orientation", &pick("sideways"), &[ORIENTATION]),
        None
    );
    assert_eq!(state(&view), "inverted");
}

#[test]
fn only_settings_with_a_row_reach_the_menu() {
    let view = PriceView::for_pane(false);
    let pane = PaneRead {
        view: &view,
        footprint: Some(window()),
        lane: None,
    };
    let rows: Vec<_> = menu_rows(pane, PANE_SETTINGS).collect();
    let shown: Vec<&str> = rows.iter().map(|(id, ..)| *id).collect();
    let with_a_row: Vec<&str> = PANE_SETTINGS
        .iter()
        .filter(|setting| setting.menu.is_some())
        .map(|setting| setting.id)
        .collect();
    assert_eq!(shown, with_a_row, "in registry order");
    assert!(!shown.contains(&FOOTPRINT_STYLE.id), "it has no row");
    let find = |id: &str| {
        let found = rows.iter().find(|(shown, ..)| *shown == id);
        let (_, row, state) = found.unwrap_or_else(|| panic!("{id}: no row"));
        (row, state)
    };
    assert_eq!(find("price_axis").1, &PaneSettingValue::On(true));
    let (row, on) = find("flip_on_drag");
    assert_eq!(
        (row.label, on),
        ("Flip on drag", &PaneSettingValue::On(true))
    );
    assert!(row.hint.contains("resting liquidity"));
}

#[test]
fn a_read_drops_a_setting_held_at_its_default() {
    let mut read = pair();
    let settings = &mut read.panes[CONTEXT].settings;
    settings.insert(FLIP_ON_DRAG.id.to_owned(), true.into());
    settings.insert(UPSIDE_DOWN.id.to_owned(), true.into());
    read.drop_default_settings(|id, index, value| holds_default(id, index, value, REGISTRY));
    assert_eq!(
        read.changes_from(&pair()),
        ["upside down"],
        "only the real change"
    );
    assert!(!read.panes[CONTEXT].settings.contains_key(FLIP_ON_DRAG.id));
}

/// A pane's "Show trades" choice is kept by the recipe a workspace saves and
/// put back on the pane that reopens it; the recipe names only what moved.
#[test]
fn show_trades_survives_a_workspace_save_and_reopen() {
    use quantick_chart_interaction::trade_display::TradeScope;
    let mut pane = opened(CONTEXT);
    pane.view.trades_mut().set_scope(TradeScope::Session);
    pane.view.trades_mut().broker = true;
    let mut recipe = pair();
    capture(&mut recipe, CONTEXT, pane.read(), PANE_SETTINGS);
    let kept: Vec<_> = recipe.panes[CONTEXT]
        .settings
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        kept,
        ["footprint_style", "trades_broker", "trades_journaled"]
    );
    let mut reopened = opened(CONTEXT);
    apply(&recipe, CONTEXT, &mut reopened.write(), PANE_SETTINGS);
    assert_eq!(reopened.view.trades(), pane.view.trades());
}

/// A saved layout keeps why the Tape is off beside its switch: dragged shut
/// comes back with its handle, switched off with none, whatever the pane held.
#[test]
fn a_saved_layout_keeps_why_the_tape_is_off() {
    for (saved, held) in [(true, false), (false, true)] {
        let mut pane = opened(CONTEXT);
        pane.flow.0.live_lane.restore_tape_dragged_shut(saved);
        let mut recipe = pair();
        capture(&mut recipe, CONTEXT, pane.read(), PANE_SETTINGS);
        let mut reopened = opened(CONTEXT);
        reopened.flow.0.live_lane.restore_tape_dragged_shut(held);
        apply(&recipe, CONTEXT, &mut reopened.write(), PANE_SETTINGS);
        assert_eq!(
            reopened.flow.0.live_lane.tape_dragged_shut(),
            Some(saved),
            "saved {saved} over a pane holding {held}"
        );
    }
}

/// The mirror for the Trail: its handle is kept with the layout too.
#[test]
fn a_saved_layout_keeps_why_the_trail_is_off() {
    for (saved, held) in [(true, false), (false, true)] {
        let trail_off = |shut| {
            let mut pane = opened(CONTEXT);
            pane.flow.0.live_lane.set_view(LaneView::TapeOnly);
            pane.flow.0.live_lane.restore_trail_dragged_shut(shut);
            pane
        };
        let mut recipe = pair();
        capture(&mut recipe, CONTEXT, trail_off(saved).read(), PANE_SETTINGS);
        let mut reopened = trail_off(held);
        apply(&recipe, CONTEXT, &mut reopened.write(), PANE_SETTINGS);
        assert_eq!(
            reopened.flow.0.live_lane.trail_dragged_shut(),
            saved,
            "saved {saved} over a pane holding {held}"
        );
    }
}

/// A closed price axis is kept by the recipe a workspace saves and put back on
/// the pane that reopens it. A recipe from before the setting, like a new pane,
/// opens it open and saves nothing about it.
#[test]
fn a_closed_price_axis_survives_a_workspace_save_and_an_old_one_opens_open() {
    let mut pane = opened(CONTEXT);
    let mut recipe = pair();
    capture(&mut recipe, CONTEXT, pane.read(), PANE_SETTINGS);
    assert!(!recipe.panes[CONTEXT].settings.contains_key(PRICE_AXIS.id));
    let mut old = opened(CONTEXT);
    apply(&recipe, CONTEXT, &mut old.write(), PANE_SETTINGS);
    assert!(old.view.is_axis_open());

    let closed = set(
        &mut pane.write(),
        PRICE_AXIS.id,
        &false.into(),
        SETTABLE_SETTINGS,
    );
    assert_eq!(closed, Some(true));
    capture(&mut recipe, CONTEXT, pane.read(), PANE_SETTINGS);
    let text = toml::to_string(&recipe).expect("a recipe is written");
    let recipe: WorkspaceRecipe = toml::from_str(&text).expect("and read back");
    let mut reopened = opened(CONTEXT);
    apply(&recipe, CONTEXT, &mut reopened.write(), PANE_SETTINGS);
    assert!(!reopened.view.is_axis_open());
}

/// A value `setting` takes other than `value`: the other switch position, or
/// another word its menu or the footprint offers.
fn another(setting: &PaneSetting, value: &PaneSettingValue) -> Value {
    let word = match value {
        PaneSettingValue::On(on) => return Value::from(!on),
        PaneSettingValue::Picked(word) => word,
    };
    let offered = setting
        .menu
        .iter()
        .flat_map(|row| row.choices)
        .map(|choice| choice.value);
    let styles = FootprintStyle::ALL.iter().map(|style| style.id());
    let other = offered.chain(styles).find(|other| other != word);
    other.expect("a second word to pick").into()
}

/// Every registered setting is read by id, and a change to any of them reads
/// back as that change alone. The table drives it: a new row needs no edit here.
#[test]
fn every_setting_reads_its_value_and_a_change_to_it() {
    for setting in PANE_SETTINGS {
        let mut pane = opened(CONTEXT);
        // The Trail takes its mark only while it is off.
        if setting.id == TRAIL_DRAGGED_SHUT.id {
            pane.flow.0.live_lane.set_view(LaneView::TapeOnly);
        }
        let mut expected = values(pane.read(), PANE_SETTINGS);
        let ids: Vec<&str> = expected.keys().map(|id| &**id).collect();
        let mut registered: Vec<&str> = PANE_SETTINGS.iter().map(|row| row.id).collect();
        registered.sort_unstable();
        assert_eq!(ids, registered, "every row, once");
        let next = another(setting, &expected[setting.id]);
        let moved = (setting.write)(&mut pane.write(), &next);
        assert_eq!(moved, Some(true), "{}", setting.id);
        let next = PaneSettingValue::of(next).expect("a switch or a word");
        expected.insert(setting.id.into(), next);
        assert_eq!(
            values(pane.read(), PANE_SETTINGS),
            expected,
            "{}",
            setting.id
        );
    }
}

/// `chart.summary` publishes these ids as keys of an open map, where the schema
/// comparison cannot see one go: removing or renaming a row, changing its kind
/// of value or renaming a word breaks readers. Add the ids and words a release
/// publishes when its schemas are retained; never edit or drop one.
#[test]
fn published_setting_ids_keep_their_name_kind_and_words() {
    let read = values(opened(CONTEXT).read(), PANE_SETTINGS);
    for (id, is_switch) in [
        ("price_axis", true),
        ("flip_on_drag", true),
        ("footprint_style", false),
        ("trades_shown", true),
        ("trades_journaled", true),
        ("trades_live", true),
        ("trades_replay", true),
        ("trades_broker", true),
    ] {
        let value = read.get(id).unwrap_or_else(|| panic!("{id} is published"));
        assert_eq!(matches!(value, PaneSettingValue::On(_)), is_switch, "{id}");
    }
    for word in ["auto", "split", "bidask", "ladder", "cluster"] {
        let mut pane = opened(CONTEXT);
        let taken = (FOOTPRINT_STYLE.write)(&mut pane.write(), &word.into());
        assert!(taken.is_some(), "{word} is published");
        let read = values(pane.read(), PANE_SETTINGS);
        let expected = PaneSettingValue::Picked(word.to_owned());
        assert_eq!(read[FOOTPRINT_STYLE.id], expected);
    }
}
