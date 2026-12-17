use super::*;

#[test]
fn the_rail_never_borrows_the_provenance_amber() {
    // Amber is reserved for data honesty (replay, backfill, inferred
    // data) and is never rail decoration — grep-guarded like the
    // indicators crate's libm rule.
    // Relative to this file, so it climbs back out of `toolrail/tests/`
    // to reach the host it greps. The one path the move had to rewrite.
    let source = include_str!("../mod.rs");
    assert!(
        !source.contains(concat!("theme::", "AM", "BER")),
        "the rail's only accent is ACCENT"
    );
}

/// The real grip docks at each screen edge it is carried to, and Esc during
/// a drag keeps the dock the rail had.
#[test]
fn dragging_the_real_grip_docks_at_each_screen_edge_and_escape_keeps_the_dock() {
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
    let ctx = egui::Context::default();
    let mut rail = ToolRail::new_rail();
    let frame =
        |rail: &mut ToolRail, events: Vec<egui::Event>| draw_rail_frame(rail, &ctx, screen, events);
    frame(&mut rail, Vec::new());
    let drag = |rail: &mut ToolRail, target: egui::Pos2, escape: bool| {
        let start = rail.view.grip_rect.expect("grip was rendered").center();
        frame(
            rail,
            vec![
                egui::Event::PointerMoved(start),
                primary_button(start, true),
            ],
        );
        frame(rail, vec![egui::Event::PointerMoved(target)]);
        if escape {
            assert!(rail.drag_active());
            let escape = egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            };
            frame(rail, vec![escape]);
            assert!(!rail.drag_active());
        }
        frame(
            rail,
            vec![
                egui::Event::PointerMoved(target),
                primary_button(target, false),
            ],
        );
    };

    for (target, expected) in [
        (egui::pos2(400.0, 10.0), ToolboxDock::Top),
        (egui::pos2(400.0, 590.0), ToolboxDock::Bottom),
        (egui::pos2(10.0, 300.0), ToolboxDock::Left),
    ] {
        drag(&mut rail, target, false);
        assert_eq!(rail.model_state.dock, expected);
        frame(&mut rail, Vec::new());
    }
    drag(&mut rail, egui::pos2(400.0, 590.0), true);
    assert_eq!(
        rail.model_state.dock,
        ToolboxDock::Left,
        "Esc aborted the drag"
    );
}

/// The painted buttons are the scene's controls at every stage, so the
/// stage table `painted_controls` owns in the model is what reaches pixels;
/// only Minimal folds the global eye and lock into More, only a stage that
/// swallows tools paints More, and a family paints one slot (a second painted
/// fib entry would name the family twice).
#[test]
fn painted_buttons_match_the_scene_controls_at_every_stage() {
    let ctx = egui::Context::default();
    let mut rail = ToolRail::new_rail();
    rail.arm(Tool::Drawing(DRAWING_TOOLS[1]));
    assert!(!rail.magnet_painted(), "undrawn rail has no magnet");
    let mut drawings = Drawings::default();
    // Along the top 400 px is Compact, 250 px Minimal, 900 px Full; down the
    // left 700 px is Full.
    for (dock, size, globals, more) in [
        (ToolboxDock::Top, egui::vec2(400.0, 600.0), true, true),
        (ToolboxDock::Top, egui::vec2(250.0, 600.0), false, true),
        (ToolboxDock::Top, egui::vec2(900.0, 600.0), true, false),
        (ToolboxDock::Left, egui::vec2(900.0, 700.0), true, false),
    ] {
        rail.set_dock(dock);
        let width = format!("{dock:?} {size:?}");
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
        rail_frame_with(&mut rail, &mut drawings, &ctx, screen, Vec::new());
        let mut scene: Vec<_> = rail.painted_controls().iter().map(|c| c.id).collect();
        // A family slot paints its shown member; the scene names the family.
        let slot = |tool: &Tool| match tool.drawing_tool().and_then(DrawingTool::family) {
            Some(family) if !scene.contains(&tool.id()) => family.id,
            _ => tool.id(),
        };
        let mut painted: Vec<_> = rail
            .view
            .button_rects
            .iter()
            .flatten()
            .map(|(tool, _)| slot(tool))
            .collect();
        painted.sort_unstable();
        scene.sort_unstable();
        assert_eq!(painted, scene, "{width}");
        assert!(rail.view.objects_rect.is_some(), "{width} keeps Objects");
        assert_eq!(rail.view.hide_all_rect.is_some(), globals, "{width}");
        assert_eq!(rail.view.lock_all_rect.is_some(), globals, "{width}");
        assert_eq!(rail.view.more_rect.is_some(), more, "{width} More");
        assert_eq!(rail.magnet_painted(), globals, "{width} magnet");
        if dock == ToolboxDock::Left {
            let retracement = DrawingTool::by_id("fib-retracement").unwrap();
            assert!(rail.button_rect(Tool::Drawing(retracement)).is_some());
        }
    }
    rail.set_visible(false);
    assert!(!rail.magnet_painted(), "hidden rail has no magnet");
}

#[test]
fn orientation_changes_positions_never_inventory() {
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 900.0));
    let mut inventories: Vec<Vec<&'static str>> = Vec::new();
    for dock in [ToolboxDock::Left, ToolboxDock::Top, ToolboxDock::Bottom] {
        let ctx = egui::Context::default();
        let mut rail = ToolRail::new_rail();
        rail.set_dock(dock);
        let mut drawings = Drawings::default();
        rail_frame_with(&mut rail, &mut drawings, &ctx, screen, Vec::new());
        let mut tools: Vec<&'static str> = rail
            .view
            .button_rects
            .iter()
            .flatten()
            .map(|(tool, _)| tool.name())
            .collect();
        tools.sort_unstable();
        inventories.push(tools);
    }
    assert!(
        inventories.windows(2).all(|pair| pair[0] == pair[1]),
        "every dock shows the same buttons at the same extent: {inventories:?}"
    );
}

#[test]
fn the_grip_leads_and_objects_trails_in_every_dock() {
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 900.0));
    for dock in [ToolboxDock::Left, ToolboxDock::Top, ToolboxDock::Bottom] {
        let ctx = egui::Context::default();
        let mut rail = ToolRail::new_rail();
        rail.set_dock(dock);
        let mut drawings = Drawings::default();
        rail_frame_with(&mut rail, &mut drawings, &ctx, screen, Vec::new());

        let grip = rail.view.grip_rect.expect("grip rendered");
        let objects = rail.view.objects_rect.expect("objects rendered");
        let rail_rect = rail.view.rail_rect.expect("rail rect recorded");
        let along = |rect: egui::Rect| {
            if dock.is_vertical() {
                rect.top()
            } else {
                rect.left()
            }
        };
        for (_, rect) in rail.view.button_rects.iter().flatten() {
            assert!(
                along(grip) <= along(*rect),
                "the grip precedes every button in {dock:?}"
            );
        }
        // The trailing cluster is pinned: Objects sits one margin off
        // the rail's far end.
        let far_gap = if dock.is_vertical() {
            rail_rect.bottom() - objects.bottom()
        } else {
            rail_rect.right() - objects.right()
        };
        assert!(
            (far_gap - TOOLBOX_MARGIN_PX).abs() < 0.6,
            "objects must trail one margin off the rail end in {dock:?}, gap {far_gap}"
        );
    }
}

#[test]
fn every_dock_position_reserves_space_outside_the_central_chart() {
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
    // The canvas with no rail at all: the right edge to beat.
    let bare = central_rect_with_rail(screen, ToolboxDock::Left, false);
    for dock in [ToolboxDock::Left, ToolboxDock::Top, ToolboxDock::Bottom] {
        let central = central_rect_with_rail(screen, dock, true);
        match dock {
            ToolboxDock::Left => assert!(central.left() >= TOOLBOX_THICKNESS_PX),
            ToolboxDock::Top => assert!(central.top() >= TOOLBOX_THICKNESS_PX),
            ToolboxDock::Bottom => {
                assert!(central.bottom() <= screen.bottom() - TOOLBOX_THICKNESS_PX);
            }
        }
        // Whichever edge it took, it never took the right one: that
        // border is the price axis and the live column.
        assert!(
            (central.right() - bare.right()).abs() < f32::EPSILON,
            "the rail docked {dock:?} still narrowed the chart from the \
                 right: {} vs {}",
            central.right(),
            bare.right()
        );
    }
}

/// The band follows the rail's long axis, so a horizontal dock scrolls
/// left/right — the chevrons are not hardcoded to up/down.
#[test]
fn the_band_scrolls_along_the_long_axis_in_every_dock() {
    let ctx = egui::Context::default();
    let mut drawings = Drawings::default();
    for (dock, screen) in [
        (
            ToolboxDock::Left,
            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 560.0)),
        ),
        (
            ToolboxDock::Top,
            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(560.0, 900.0)),
        ),
        (
            ToolboxDock::Bottom,
            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(560.0, 900.0)),
        ),
    ] {
        let mut rail = ToolRail::new_rail();
        rail.set_dock(dock);
        rail_frame_with(&mut rail, &mut drawings, &ctx, screen, Vec::new());
        let band = rail.view.band_rect.expect("the band renders in every dock");
        let (leading, _) = rail.view.band_leading_arrow.expect("leading chevron");
        let (trailing, _) = rail.view.band_trailing_arrow.expect("trailing chevron");
        // The band is a window onto the tools, not a claim on the rail:
        // it must never eat the far cluster's room. Measured along the
        // long axis only — the trailing cluster's short-axis placement
        // on a horizontal dock is wrong on `main` too, in every stage,
        // and fixing that is not this change's job.
        let objects = rail
            .view
            .objects_rect
            .unwrap_or_else(|| panic!("{dock:?} kept its Objects button"));
        let rail_rect = rail.view.rail_rect.expect("rail rendered");
        assert!(
            rail.view.magnet_rect.is_some() && rail.view.lock_all_rect.is_some(),
            "{dock:?} kept its trailing cluster"
        );
        if dock.is_vertical() {
            assert!(
                objects.top() > trailing.bottom() && objects.bottom() <= rail_rect.bottom(),
                "{dock:?} keeps Objects past the band, inside the rail"
            );
        } else {
            assert!(
                objects.left() > trailing.right() && objects.right() <= rail_rect.right(),
                "{dock:?} keeps Objects past the band, inside the rail"
            );
        }
        if dock.is_vertical() {
            assert!(leading.bottom() <= band.top() + 1.0, "{dock:?} up chevron");
            assert!(
                trailing.top() >= band.bottom() - 1.0,
                "{dock:?} down chevron"
            );
        } else {
            assert!(
                leading.right() <= band.left() + 1.0,
                "{dock:?} left chevron"
            );
            assert!(
                trailing.left() >= band.right() - 1.0,
                "{dock:?} right chevron"
            );
        }
    }
}

#[test]
fn top_rail_has_no_unpainted_gutter() {
    for source in [quantick_appearance::LIGHT, quantick_appearance::DARK] {
        for width in [1000.0, 1280.0] {
            let ctx = egui::Context::default();
            let mut appearance = quantick_appearance::Appearance::default();
            appearance.apply(source).unwrap();
            theme::sync(&ctx, &appearance);
            let mut rail = ToolRail::new_rail();
            let mut drawings = Drawings::default();
            for dock in [
                ToolboxDock::Left,
                ToolboxDock::Top,
                ToolboxDock::Bottom,
                ToolboxDock::Top,
            ] {
                rail.set_dock(dock);
                for _ in 0..3 {
                    let mut remaining = egui::Rect::NOTHING;
                    let output = ctx.test_pass(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(width, 780.0),
                            )),
                            ..Default::default()
                        },
                        |ctx| {
                            rail.draw(ctx, &mut drawings, &mut false);
                            remaining = ctx.root_ui(|ui| ui.available_rect_before_wrap());
                        },
                    );
                    if dock == ToolboxDock::Top {
                        assert_eq!(
                            remaining.top(),
                            TOOLBOX_THICKNESS_PX,
                            "the rail reserves only the painted band"
                        );
                        let at = egui::pos2(width / 2.0, remaining.top() - 2.0);
                        assert!(output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Rect(rect) if shape.clip_rect.contains(at) && rect.rect.contains(at) && rect.fill == theme::get(&ctx).chrome())), "reserved rail is painted to its bottom edge");
                        for control in [
                            rail.view.objects_rect,
                            rail.view.magnet_rect,
                            rail.view.hide_all_rect,
                            rail.view.lock_all_rect,
                        ]
                        .into_iter()
                        .flatten()
                        {
                            assert!(
                                control.top() >= 0.0 && control.bottom() <= TOOLBOX_THICKNESS_PX,
                                "trailing control is inside the painted band: {control:?}"
                            );
                        }
                    }
                }
            }
        }
    }
}
