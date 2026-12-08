//! The quick-range bar turns the ruler into a shape: the leg's anchors carry
//! over exactly, and the channel waits for the trader's width click.

use super::bare_canvas::app_with_history as bare_app_with_history;
use super::drawings_tests::{
    click_quick_range_action, drag_quick_range, quick_range_ends, secondary_button,
};
use super::*;
use crate::surfaces::drawing_chrome::QuickRangeAction as Action;

/// A settled ruler, and the feed channel that keeps its series alive.
struct Ruler {
    ctx: egui::Context,
    app: QuantickApp,
    start: egui::Pos2,
    end: egui::Pos2,
    _commands: mpsc::Receiver<FeedCommand>,
}

fn ruler(levelled: bool) -> Ruler {
    let ctx = egui::Context::default();
    let (mut app, commands) = bare_app_with_history(200);
    run_frame_at(&mut app, &ctx, TEST_WINDOW);
    let (_, start, end) = quick_range_ends(&app);
    if levelled {
        for events in [
            vec![
                egui::Event::PointerMoved(start),
                secondary_button(start, true),
            ],
            vec![egui::Event::PointerMoved(end)],
            vec![egui::Event::PointerMoved(end), secondary_button(end, false)],
        ] {
            run_frame_with_modifiers(&mut app, &ctx, events, egui::Modifiers::SHIFT);
        }
    } else {
        drag_quick_range(&mut app, &ctx, start, end);
    }
    Ruler {
        ctx,
        app,
        start,
        end,
        _commands: commands,
    }
}

/// The wire carries prices at `ANNOTATION_PRICE_DECIMALS`; bars and times exactly.
fn same_price(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-8
}

fn same_points(
    placed: &[crate::drawings::ChartPoint],
    leg: &[crate::drawings::ChartPoint],
) -> bool {
    placed.len() == leg.len()
        && placed
            .iter()
            .zip(leg)
            .all(|(a, b)| a.bar == b.bar && a.time_ms == b.time_ms && same_price(a.price, b.price))
}

fn drawings(app: &QuantickApp) -> &[crate::drawings::Drawing] {
    app.active_tab().flow_pane.drawings.items()
}

/// The ruler's leg becomes the shape's anchors exactly. Which tool each
/// action places is `quantick_ui_model`'s table
/// (`each_action_places_its_own_drawing_tool_through_its_own_capability`); this is the hand-off.
#[test]
fn a_rectangle_takes_the_legs_two_anchors() {
    let Ruler {
        ctx,
        mut app,
        _commands,
        ..
    } = ruler(false);
    let leg = app
        .surfaces
        .drawing_chrome
        .quick_range_read()
        .paint_anchors()
        .unwrap();
    click_quick_range_action(&mut app, &ctx, Action::Rectangle);
    assert!(
        control_quick_range(&app).is_none(),
        "the action consumed the range"
    );
    let placed = drawings(&app);
    assert_eq!(placed.len(), 1);
    assert_eq!(placed[0].tool.id(), "rectangle");
    assert!(
        same_points(&placed[0].points, &leg),
        "the rectangle keeps the leg: {:?}",
        placed[0].points
    );
}

#[test]
fn horizontal_row_places_each_distinct_anchor_price() {
    for levelled in [false, true] {
        let Ruler {
            ctx,
            mut app,
            _commands,
            ..
        } = ruler(levelled);
        let leg = app
            .surfaces
            .drawing_chrome
            .quick_range_read()
            .paint_anchors()
            .unwrap();
        let top = leg[0].price.max(leg[1].price);
        let bottom = leg[0].price.min(leg[1].price);
        assert_eq!(top == bottom, levelled);
        click_quick_range_action(&mut app, &ctx, Action::Horizontal);
        let placed = drawings(&app);
        assert_eq!(placed.len(), if levelled { 1 } else { 2 });
        assert!(
            placed
                .iter()
                .all(|drawing| drawing.tool.id() == "horizontal-line")
        );
        assert!(same_price(placed[0].points[0].price, top));
        if !levelled {
            assert!(same_price(placed[1].points[0].price, bottom));
        }
    }
}

#[test]
fn the_channel_keeps_the_leg_and_takes_its_width_from_the_next_click() {
    for (above, offset) in [(true, -70.0), (false, 70.0)] {
        let Ruler {
            ctx,
            mut app,
            start,
            end,
            _commands,
        } = ruler(false);
        let leg = app
            .surfaces
            .drawing_chrome
            .quick_range_read()
            .paint_anchors()
            .unwrap();
        click_quick_range_action(&mut app, &ctx, Action::Channel);
        run_frame(&mut app, &ctx);
        let pane = &app.active_tab().flow_pane;
        assert!(pane.drawings.items().is_empty(), "nothing placed yet");
        let draft = pane.drawings.draft().expect("the leg is a pending channel");
        assert_eq!(draft.tool.id(), "parallel-channel");
        assert_eq!(draft.points, leg);
        assert!(control_quick_range(&app).is_none(), "box gone");

        let middle = egui::pos2((start.x + end.x) / 2.0, (start.y + end.y) / 2.0 + offset);
        click_chart(&mut app, &ctx, middle);
        let placed = drawings(&app);
        assert_eq!(placed.len(), 1);
        assert_eq!(placed[0].tool.id(), "parallel-channel");
        assert_eq!(placed[0].points[..2], leg);
        let base = (leg[0].price + leg[1].price) / 2.0;
        assert_eq!(placed[0].points[2].price > base, above, "{above}");
        assert!(app.active_tab().flow_pane.drawings.draft().is_none());
    }
}
