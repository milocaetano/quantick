//! The scene walk over a fake window: what it lists, in which order, and why.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![allow(clippy::unreachable)]

use std::cell::Cell;

use super::*;
use quantick_chart_interaction::tool_rail::RailControlKind;
use quantick_control_wire::native_window::WINDOW_STATE_CAPABILITY_ID;

const RECT: ScreenRect = ScreenRect {
    min_x: 10.0,
    min_y: 20.0,
    width: 30.0,
    height: 40.0,
};

/// A window that painted only what each test gives it.
#[derive(Default)]
struct Fake {
    title: Option<TitleBar>,
    title_controls: Vec<&'static str>,
    panes: Vec<PaneRow>,
    /// The context stack's dividers: upper pane, lower pane, rect.
    dividers: Vec<(u64, u64, ScreenRect)>,
    /// Each tab, and where the strip drew it.
    strip: Vec<(u64, Option<ScreenRect>)>,
    /// How many strip rows the walk asked for.
    strip_lent: Cell<usize>,
    rail: Vec<RailControl>,
    magnet: Option<bool>,
    dock_visible: bool,
    settings: SettingsShown,
}

impl SceneSource for Fake {
    fn captured(&self) -> Option<&SceneSnapshot> {
        None
    }
    fn window_id(&self) -> u64 {
        1
    }
    fn active_tab_id(&self) -> u64 {
        7
    }
    fn focused_side(&self) -> PaneSide {
        PaneSide::Flow
    }
    fn title_bar(&self) -> Option<TitleBar> {
        self.title
    }
    fn visit_title_controls(&self, visit: &mut dyn FnMut(&'static str, ScreenRect)) {
        for id in &self.title_controls {
            visit(id, RECT);
        }
    }
    fn visit_panes(&self, visit: &mut dyn FnMut(PaneRow)) {
        self.panes.iter().copied().for_each(visit);
    }
    fn visit_dividers(&self, visit: &mut dyn FnMut(u64, u64, ScreenRect)) {
        for &(upper, lower, rect) in &self.dividers {
            visit(upper, lower, rect);
        }
    }
    fn visit_quick_range(&self, _: &mut dyn FnMut(QuickRangeRow)) {}
    fn visit_pane_headers(&self, _: &mut dyn FnMut(HeaderRow<'_>)) {}
    fn visit_toolbar(&self, _: &mut dyn FnMut(DrawnRow<'_>)) {}
    fn visit_cell_menu(&self, _: &mut dyn FnMut(SceneParts<'_>, ScreenRect)) {}
    fn visit_rail(&self, visit: &mut dyn FnMut(&RailControl)) {
        self.rail.iter().for_each(visit);
    }
    fn magnet(&self) -> Option<bool> {
        self.magnet
    }
    fn dock(&self) -> Option<DockLend<'_>> {
        self.dock_visible.then_some(DockLend {
            open: None,
            alerts_open: false,
            ticket: Default::default(),
            route: None,
        })
    }
    fn settings_shown(&self) -> SettingsShown {
        self.settings
    }
    fn feed_drawn(&self) -> FeedDrawn {
        FeedDrawn::default()
    }
    fn feed_status(&self) -> FeedLend<'_> {
        unreachable!("nothing of the feed's corner was drawn")
    }
    fn visit_strip(&self, visit: &mut dyn FnMut(StripRow<'_>) -> bool) {
        for &(tab_id, rect) in &self.strip {
            self.strip_lent.set(self.strip_lent.get() + 1);
            let row = StripRow {
                tab_id,
                label: "ES",
                rect,
                description: None,
            };
            if !visit(row) {
                return;
            }
        }
    }
}

fn pane(pane_id: u64, side: PaneSide, shown: Option<LaneView>) -> PaneRow {
    PaneRow {
        pane_id,
        side,
        shown,
        rect: Some(RECT),
    }
}

fn ids(scene: &SceneSnapshot) -> Vec<&str> {
    (scene.controls.iter())
        .map(|control| control.control_id.as_str())
        .collect()
}

fn control<'a>(scene: &'a SceneSnapshot, id: &str) -> &'a SceneControlSnapshot {
    (scene.controls.iter())
        .find(|control| control.control_id == id)
        .unwrap_or_else(|| panic!("the scene lists {id}"))
}

/// Every refusal `rect_bounds` makes, through the canvas that reports it.
#[test]
fn a_canvas_names_the_refusal_its_rectangle_earns() {
    let rows = [
        ("not drawn", None, "the_pane_has_not_been_drawn_yet"),
        (
            "negative width",
            Some(ScreenRect {
                width: -1.0,
                ..RECT
            }),
            "the_panes_rectangle_is_not_a_reportable_number",
        ),
        (
            "NaN height",
            Some(ScreenRect {
                height: f32::NAN,
                ..RECT
            }),
            "the_panes_rectangle_is_not_a_reportable_number",
        ),
        (
            "coordinate past every decimal",
            Some(ScreenRect {
                min_x: 1.0e30,
                ..RECT
            }),
            "the_panes_rectangle_is_not_a_reportable_number",
        ),
    ];
    for (row, rect, reason) in rows {
        let fake = Fake {
            panes: vec![PaneRow {
                rect,
                ..pane(2, PaneSide::Flow, None)
            }],
            ..Fake::default()
        };
        let scene = scene_snapshot(&fake);
        let canvas = control(&scene, "pane.2.canvas");
        assert_eq!(canvas.bounds, None, "{row}");
        assert_eq!(
            canvas.bounds_availability.reason.as_deref(),
            Some(reason),
            "{row}"
        );
        assert_eq!(scene.focused_pane_id.map(|id| id.get()), Some(2), "{row}");
    }
    let Bounds::Rect(bounds) = rect_bounds(RECT) else {
        panic!("a plain rectangle is reported");
    };
    assert_eq!(
        (bounds.x_pt.as_str(), bounds.width_pt.as_str()),
        ("10", "30")
    );
}

/// A drawn context divider is an action named by the pair it sits between,
/// operated by the pair resize the pointer's handle also takes.
#[test]
fn a_drawn_context_divider_is_a_control_named_by_its_pair() {
    let fake = Fake {
        dividers: vec![(11, 12, RECT)],
        ..Fake::default()
    };
    let scene = scene_snapshot(&fake);
    assert_eq!(ids(&scene), ["tab.7.context_divider.11.12"]);
    let divider = control(&scene, "tab.7.context_divider.11.12");
    assert_eq!(
        divider.capability_id.as_deref(),
        Some(crate::layout::RESIZE_PAIR_CAPABILITY_ID)
    );
    assert!(divider.bounds.is_some(), "the drawn rect is reported");
}

#[test]
fn a_strip_longer_than_the_ceiling_stops_the_walk_and_says_so() {
    let fake = Fake {
        strip: (1..=CONTROL_SCENE_MAX_CONTROLS as u64 + 5)
            .map(|id| (id, None))
            .collect(),
        ..Fake::default()
    };
    let scene = scene_snapshot(&fake);
    assert_eq!(scene.controls.len(), CONTROL_SCENE_MAX_CONTROLS);
    assert_eq!(
        scene.coverage.reason.as_deref(),
        Some("control_count_exceeded_the_scene_limit")
    );
    assert_eq!(
        fake.strip_lent.get(),
        CONTROL_SCENE_MAX_CONTROLS + 1,
        "the walk stops at the first tab past the ceiling"
    );
}

#[test]
fn a_walk_that_fits_reports_its_regions_and_never_full_coverage() {
    let scene = scene_snapshot(&Fake::default());
    assert_eq!(
        scene.covered_regions,
        [
            SceneOwnerKindDto::Tab,
            SceneOwnerKindDto::Toolbar,
            SceneOwnerKindDto::ToolRail,
            SceneOwnerKindDto::Dock,
            SceneOwnerKindDto::FeedStatus,
            SceneOwnerKindDto::TabStrip,
        ]
    );
    assert!(!scene.coverage.available);
    assert_eq!(
        scene.coverage.reason.as_deref(),
        Some("only_the_named_group_of_each_covered_region_is_enumerated")
    );
}

#[test]
fn home_lists_no_canvas_and_selects_no_chip() {
    let fake = Fake {
        title: Some(TitleBar {
            home_shown: true,
            home: Some(RECT),
            ..TitleBar::default()
        }),
        panes: vec![pane(1, PaneSide::Flow, None)],
        strip: vec![(7, Some(RECT))],
        ..Fake::default()
    };
    let scene = scene_snapshot(&fake);
    assert_eq!(scene.active_surface, ActiveSurfaceDto::Home);
    assert_eq!(scene.focused_pane_id, None);
    assert_eq!(ids(&scene), ["tab_strip.tab.7", "tab_strip.home"]);
    assert!(!control(&scene, "tab_strip.tab.7").selected);
    assert!(control(&scene, "tab_strip.home").selected);
}

#[test]
fn a_tab_the_drawn_strip_left_out_is_not_listed() {
    let mut fake = Fake {
        title: Some(TitleBar::default()),
        strip: vec![(7, Some(RECT)), (8, None)],
        ..Fake::default()
    };
    let scene = scene_snapshot(&fake);
    assert_eq!(ids(&scene), ["tab_strip.tab.7"]);
    assert!(scene.controls[0].selected);
    // Without a recorded strip every tab is listed, its rectangle unknown.
    fake.title = None;
    let scene = scene_snapshot(&fake);
    assert_eq!(ids(&scene), ["tab_strip.tab.7", "tab_strip.tab.8"]);
    let tab = control(&scene, "tab_strip.tab.8");
    assert_eq!(tab.bounds, None);
    assert_eq!(tab.bounds_availability, bounds_not_recorded());
}

#[test]
fn a_maximized_window_offers_restore_and_both_state_buttons_name_their_call() {
    let fake = Fake {
        title: Some(TitleBar {
            maximized: true,
            ..TitleBar::default()
        }),
        title_controls: vec!["minimize", "maximize", "close"],
        ..Fake::default()
    };
    let scene = scene_snapshot(&fake);
    let maximize = control(&scene, "tab_strip.maximize");
    assert_eq!(maximize.label, "Restore window");
    assert!(maximize.selected);
    assert!(!control(&scene, "tab_strip.minimize").selected);
    for id in ["tab_strip.minimize", "tab_strip.maximize"] {
        assert_eq!(
            control(&scene, id).capability_id.as_deref(),
            Some(WINDOW_STATE_CAPABILITY_ID),
            "{id}"
        );
    }
    assert_eq!(control(&scene, "tab_strip.close").capability_id, None);
}

#[test]
fn the_rail_lists_what_it_painted_under_its_registry_and_a_folded_one_nothing() {
    let painted = Fake {
        rail: vec![
            RailControl {
                kind: RailControlKind::Family,
                id: "brush",
                label: "Brushes",
                armed: true,
            },
            // A starred tool is painted a second time in the pinned section,
            // so it answers to a name of its own beside its run slot.
            RailControl {
                kind: RailControlKind::Favorite,
                id: "measure",
                label: "Measure",
                armed: false,
            },
        ],
        magnet: Some(true),
        ..Fake::default()
    };
    let scene = scene_snapshot(&painted);
    assert_eq!(
        ids(&scene),
        [
            "tool_rail.family.brush",
            "tool_rail.favorite.measure",
            "tool_rail.toggle.magnet"
        ]
    );
    assert!(control(&scene, "tool_rail.family.brush").selected);
    assert_eq!(
        control(&scene, "tool_rail.toggle.magnet")
            .capability_id
            .as_deref(),
        Some(quantick_control_wire::drawing_magnet::DRAWING_MAGNET_CAPABILITY_ID)
    );
    assert!(ids(&scene_snapshot(&Fake::default())).is_empty());
}

#[test]
fn a_hidden_dock_lists_nothing_and_a_shown_one_its_alerts_door_and_tabs() {
    assert!(ids(&scene_snapshot(&Fake::default())).is_empty());
    let fake = Fake {
        dock_visible: true,
        ..Fake::default()
    };
    let scene = scene_snapshot(&fake);
    assert_eq!(scene.controls.len(), 1 + DockTab::ALL.len());
    assert_eq!(
        scene.controls[0].capability_id.as_deref(),
        Some(quantick_control_wire::alerts::OPEN)
    );
}

#[test]
fn settings_lists_every_section_and_agent_access_names_no_call() {
    let fake = Fake {
        settings: SettingsShown {
            section: Some(SettingsSection::AgentAccess),
            chart_tab: None,
        },
        ..Fake::default()
    };
    let scene = scene_snapshot(&fake);
    assert_eq!(scene.controls.len(), SettingsSection::ALL.len());
    for section in SettingsSection::ALL {
        let listed = control(&scene, section.control_id());
        let agent = section == SettingsSection::AgentAccess;
        assert_eq!(listed.selected, agent, "{}", section.control_id());
        assert_eq!(
            listed.capability_id.is_none(),
            agent,
            "{}",
            section.control_id()
        );
    }
}

#[test]
fn the_chart_settings_window_lists_its_tabs_only_while_it_is_up() {
    let fake = Fake {
        settings: SettingsShown {
            section: None,
            chart_tab: Some(ChartSettingsTab::Footprint),
        },
        ..Fake::default()
    };
    let scene = scene_snapshot(&fake);
    let listed: Vec<_> = (scene.controls.iter())
        .map(|control| (control.control_id.as_str(), control.selected))
        .collect();
    assert_eq!(
        listed,
        [
            ("chart_settings.tab.candles", false),
            ("chart_settings.tab.footprint", true),
        ]
    );
}

#[test]
fn a_flow_pane_whose_view_carries_no_bars_lists_no_header_line() {
    let listed = |side, shown| {
        let fake = Fake {
            panes: vec![pane(3, side, shown)],
            ..Fake::default()
        };
        ids(&scene_snapshot(&fake)).contains(&"pane_header.3.bars")
    };
    assert!(!listed(PaneSide::Flow, Some(LaneView::TapeOnly)));
    assert!(listed(PaneSide::Flow, Some(LaneView::Beside)));
    assert!(
        listed(PaneSide::Time(0), Some(LaneView::TapeOnly)),
        "a time pane always carries its header line"
    );
}
