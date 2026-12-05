//! The scene walk over a fake window: what it lists, in which order, and why.

use super::*;
use crate::wire::native_window::WINDOW_STATE_CAPABILITY_ID;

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
    strip: Vec<u64>,
    rail: Vec<RailControl>,
    dock_visible: bool,
    settings: Option<SettingsSection>,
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
    fn visit_dividers(&self, _: &mut dyn FnMut(u64, u64, ScreenRect)) {}
    fn visit_quick_range(&self, _: &mut dyn FnMut(QuickRangeRow)) {}
    fn visit_pane_headers(&self, _: &mut dyn FnMut(HeaderRow<'_>)) {}
    fn visit_toolbar(&self, _: &mut dyn FnMut(DrawnRow<'_>)) {}
    fn visit_cell_menu(&self, _: &mut dyn FnMut(&CellRow, ScreenRect)) {}
    fn visit_rail(&self, visit: &mut dyn FnMut(&RailControl)) {
        self.rail.iter().for_each(visit);
    }
    fn magnet(&self) -> Option<bool> {
        None
    }
    fn dock(&self) -> Option<DockLend<'_>> {
        self.dock_visible.then_some(DockLend {
            open: None,
            alerts_open: false,
            route: None,
        })
    }
    fn settings_section(&self) -> Option<SettingsSection> {
        self.settings
    }
    fn feed_drawn(&self) -> FeedDrawn {
        FeedDrawn::default()
    }
    fn feed_status(&self) -> FeedLend<'_> {
        unreachable!("nothing of the feed's corner was drawn")
    }
    fn visit_strip(&self, visit: &mut dyn FnMut(StripRow<'_>) -> bool) {
        for &tab_id in &self.strip {
            let row = StripRow {
                tab_id,
                label: "ES",
                rect: self.title.map(|_| RECT),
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

#[test]
fn rect_bounds_refuses_a_rectangle_no_wire_number_carries() {
    let rows = [
        ("negative width", -1.0, 0.0),
        ("NaN height", 1.0, f32::NAN),
        ("coordinate past every decimal", 1.0e30, 1.0),
    ];
    for (row, width, value) in rows {
        let rect = ScreenRect {
            min_x: if row.starts_with("coordinate") {
                value
            } else {
                0.0
            },
            min_y: 0.0,
            width,
            height: if row.starts_with("NaN") { value } else { 1.0 },
        };
        assert_eq!(rect_bounds(rect), Bounds::NotReportable, "{row}");
    }
    let Bounds::Rect(bounds) = rect_bounds(RECT) else {
        panic!("a plain rectangle is reported");
    };
    assert_eq!(
        (bounds.x_pt.as_str(), bounds.width_pt.as_str()),
        ("10", "30")
    );
}

#[test]
fn a_canvas_drawn_into_an_unreportable_rectangle_says_which_refusal_it_is() {
    let mut fake = Fake::default();
    fake.panes = vec![
        PaneRow {
            rect: None,
            ..pane(1, PaneSide::Time(0), None)
        },
        PaneRow {
            rect: Some(ScreenRect {
                width: -1.0,
                ..RECT
            }),
            ..pane(2, PaneSide::Flow, None)
        },
    ];
    let scene = scene_snapshot(&fake);
    for (id, reason) in [
        ("pane.1.canvas", "the_pane_has_not_been_drawn_yet"),
        (
            "pane.2.canvas",
            "the_panes_rectangle_is_not_a_reportable_number",
        ),
    ] {
        let canvas = control(&scene, id);
        assert_eq!(canvas.bounds, None, "{id}");
        assert_eq!(
            canvas.bounds_availability.reason.as_deref(),
            Some(reason),
            "{id}"
        );
    }
    assert_eq!(scene.focused_pane_id.map(|id| id.get()), Some(2));
}

#[test]
fn a_strip_longer_than_the_ceiling_truncates_and_says_so() {
    let mut fake = Fake::default();
    fake.strip = (1..=CONTROL_SCENE_MAX_CONTROLS as u64 + 5).collect();
    let scene = scene_snapshot(&fake);
    assert_eq!(scene.controls.len(), CONTROL_SCENE_MAX_CONTROLS);
    assert_eq!(
        scene.coverage.reason.as_deref(),
        Some("control_count_exceeded_the_scene_limit")
    );
}

#[test]
fn a_walk_that_fits_reports_its_regions_and_never_full_coverage() {
    let scene = scene_snapshot(&Fake::default());
    assert_eq!(scene.covered_regions, COVERED_REGIONS.to_vec());
    assert_eq!(
        scene.covered_regions.first(),
        Some(&SceneOwnerKindDto::Tab),
        "the canvases are walked first, so the ceiling never cuts one"
    );
    assert!(!scene.coverage.available);
    assert_eq!(
        scene.coverage.reason.as_deref(),
        Some("only_the_named_group_of_each_covered_region_is_enumerated")
    );
}

#[test]
fn home_lists_no_canvas_and_selects_no_chip() {
    let mut fake = Fake::default();
    fake.title = Some(TitleBar {
        home_shown: true,
        home: Some(RECT),
        ..TitleBar::default()
    });
    fake.panes = vec![pane(1, PaneSide::Flow, None)];
    fake.strip = vec![7];
    let scene = scene_snapshot(&fake);
    assert_eq!(scene.active_surface, ActiveSurfaceDto::Home);
    assert_eq!(scene.focused_pane_id, None);
    assert_eq!(ids(&scene), ["tab_strip.tab.7", "tab_strip.home"]);
    assert!(!control(&scene, "tab_strip.tab.7").selected);
    assert!(control(&scene, "tab_strip.home").selected);
}

#[test]
fn a_tab_the_drawn_strip_left_out_is_not_listed() {
    let mut fake = Fake::default();
    fake.title = Some(TitleBar::default());
    fake.strip = vec![7];
    let mut scene = scene_snapshot(&fake);
    assert_eq!(ids(&scene), ["tab_strip.tab.7"]);
    assert!(scene.controls[0].selected);
    // Without a recorded strip the same tab is listed, its rectangle unknown.
    fake.title = None;
    scene = scene_snapshot(&fake);
    let tab = control(&scene, "tab_strip.tab.7");
    assert_eq!(tab.bounds, None);
    assert_eq!(tab.bounds_availability, bounds_not_recorded());
}

#[test]
fn a_maximized_window_offers_restore_and_both_state_buttons_name_their_call() {
    let mut fake = Fake::default();
    fake.title = Some(TitleBar {
        maximized: true,
        ..TitleBar::default()
    });
    fake.title_controls = vec!["minimize", "maximize", "close"];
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
fn a_folded_rail_and_a_hidden_dock_list_nothing() {
    let scene = scene_snapshot(&Fake::default());
    let owners = [SceneOwnerKindDto::ToolRail, SceneOwnerKindDto::Dock];
    assert!(
        !(scene.controls.iter()).any(|control| owners.contains(&control.owner.kind)),
        "{:?}",
        ids(&scene)
    );
    let mut fake = Fake::default();
    fake.dock_visible = true;
    let scene = scene_snapshot(&fake);
    assert_eq!(scene.controls.len(), 1 + DockTab::ALL.len());
    assert_eq!(
        scene.controls[0].capability_id.as_deref(),
        Some(crate::wire::alerts::OPEN)
    );
}

#[test]
fn settings_lists_every_section_and_agent_access_names_no_call() {
    let mut fake = Fake::default();
    fake.settings = Some(SettingsSection::AgentAccess);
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
fn a_flow_pane_whose_view_carries_no_bars_lists_no_header_line() {
    let header = |shown| {
        let mut fake = Fake::default();
        fake.panes = vec![pane(3, PaneSide::Flow, shown)];
        ids(&scene_snapshot(&fake)).contains(&"pane_header.3.bars")
    };
    assert!(!header(Some(LaneView::TapeOnly)));
    assert!(header(Some(LaneView::Beside)));
    let mut fake = Fake::default();
    fake.panes = vec![pane(4, PaneSide::Time(0), Some(LaneView::TapeOnly))];
    let scene = scene_snapshot(&fake);
    assert_eq!(
        ids(&scene),
        [
            "pane.4.canvas",
            "pane_header.4.bars",
            "pane_header.4.indicators"
        ],
        "a time pane always carries its header line"
    );
}
