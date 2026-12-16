use super::*;

/// The bug this branch closes: starring past the rail's height used to
/// drop the entire tool run for the More menu. Now every tool is still
/// reachable by scrolling, every pin still exists, and each chevron is live
/// only while its own end of the band has travel.
#[test]
fn no_tool_is_unreachable_and_each_chevron_is_live_only_while_its_end_has_travel() {
    let screen = scrolling_screen();
    let ctx = egui::Context::default();
    let mut rail = ToolRail::new_rail();
    rail.set_favorites(&tool_ids(6));
    assert_eq!(rail.favorites().len(), 6, "six pins are live");

    let mut drawings = Drawings::default();
    rail_frame_with(&mut rail, &mut drawings, &ctx, screen, Vec::new());
    assert!(
        rail.view.band_rect.is_some(),
        "the rail scrolls instead of collapsing to Compact"
    );
    assert!(
        rail.view.more_rect.is_none(),
        "no tool was swallowed into More"
    );
    let live = |arrow: Option<(egui::Rect, bool)>| arrow.expect("chevron rendered").1;
    assert!(
        !live(rail.view.band_leading_arrow),
        "nothing above the band at rest"
    );
    assert!(
        live(rail.view.band_trailing_arrow),
        "the run overflows, so the band can descend"
    );

    let mut seen: Vec<DrawingTool> = tools_on_screen(&rail);
    for _ in 0..40 {
        let Some((arrow, true)) = rail.view.band_trailing_arrow else {
            break;
        };
        click_chevron(&mut rail, &mut drawings, &ctx, screen, arrow);
        assert!(rail.view.band_offset > 0.0, "the click moved the band");
        assert!(
            live(rail.view.band_leading_arrow),
            "the way back opens as soon as the band moves"
        );
        for tool in tools_on_screen(&rail) {
            if !seen.contains(&tool) {
                seen.push(tool);
            }
        }
    }
    assert!(
        !live(rail.view.band_trailing_arrow),
        "the chevron dies at the end of travel"
    );

    for tool in DRAWING_TOOLS {
        let folded = tool_slots().iter().any(|slot| match slot {
            RailSlot::Family { members, .. } => {
                members.contains(&tool) && members.first() != Some(&tool)
            }
            RailSlot::Single(_) => false,
        });
        assert!(
            folded || seen.contains(&tool),
            "{} never became reachable by scrolling",
            tool.id()
        );
    }
}

/// Arming a tool by shortcut pulls the band to it. Without this the
/// rail can show a scrolled-away run while a tool the trader cannot see
/// is armed — they would not know what the next click draws.
#[test]
fn arming_a_scrolled_away_tool_brings_it_back_into_view() {
    let screen = scrolling_screen();
    let ctx = egui::Context::default();
    let mut rail = ToolRail::new_rail();
    let mut drawings = Drawings::default();
    rail_frame_with(&mut rail, &mut drawings, &ctx, screen, Vec::new());

    // The last registry tool is past the band's floor by construction.
    let last = *DRAWING_TOOLS.last().expect("the registry is not empty");
    assert!(
        !tools_on_screen(&rail).contains(&last),
        "the fixture must start with that tool out of view"
    );

    rail.arm(Tool::Drawing(last));
    rail_frame_with(&mut rail, &mut drawings, &ctx, screen, Vec::new());
    assert!(
        tools_on_screen(&rail).contains(&last),
        "arming scrolled the band to the armed tool"
    );

    // And the band stays put afterwards: a reveal is a one-frame event,
    // never a magnet that fights the trader scrolling away.
    let settled = rail.view.band_offset;
    let up = rail.view.band_leading_arrow.expect("leading chevron").0;
    click_chevron(&mut rail, &mut drawings, &ctx, screen, up);
    assert!(
        rail.view.band_offset < settled,
        "the band scrolled away and was not dragged back"
    );
}

/// The wheel scrolls the same band the chevrons do. A trader whose hand
/// is already on the mouse should not have to find a 14 px arrow.
#[test]
fn the_wheel_scrolls_the_band() {
    let screen = scrolling_screen();
    let ctx = egui::Context::default();
    let mut rail = ToolRail::new_rail();
    let mut drawings = Drawings::default();
    rail_frame_with(&mut rail, &mut drawings, &ctx, screen, Vec::new());
    let over = rail.view.band_rect.expect("the band renders").center();
    assert_eq!(rail.view.band_offset, 0.0, "the band starts at the top");

    for _ in 0..4 {
        rail_frame_with(
            &mut rail,
            &mut drawings,
            &ctx,
            screen,
            vec![
                egui::Event::PointerMoved(over),
                egui::Event::MouseWheel {
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Unknown,
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -40.0),
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
    assert!(
        rail.view.band_offset > 0.0,
        "the wheel moved the band, offset={}",
        rail.view.band_offset
    );
}

/// "I cannot get it back to how it was": unstarring down to a rail that
/// fits must leave no scroll residue behind.
#[test]
fn unstarring_back_to_a_rail_that_fits_leaves_no_residue() {
    let screen = scrolling_screen();
    let ctx = egui::Context::default();
    let mut rail = ToolRail::new_rail();
    rail.set_favorites(&tool_ids(6));
    let mut drawings = Drawings::default();
    rail_frame_with(&mut rail, &mut drawings, &ctx, screen, Vec::new());
    let down = rail.view.band_trailing_arrow.expect("trailing chevron").0;
    click_chevron(&mut rail, &mut drawings, &ctx, screen, down);
    assert!(rail.view.band_offset > 0.0, "the band is scrolled");

    for tool in DRAWING_TOOLS.iter().take(6) {
        rail.toggle_favorite(*tool);
    }
    assert!(rail.favorites().is_empty(), "every pin was removed");

    let tall = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 900.0));
    rail_frame_with(&mut rail, &mut drawings, &ctx, tall, Vec::new());
    assert_eq!(rail.view.band_offset, 0.0, "the offset went home");
    assert!(
        rail.view.band_leading_arrow.is_none() && rail.view.band_trailing_arrow.is_none(),
        "a rail that fits shows no navigation chrome"
    );
    assert!(rail.view.band_rect.is_none(), "and no band");
}
