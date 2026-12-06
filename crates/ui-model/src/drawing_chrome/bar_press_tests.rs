use super::*;
use quantick_drawings::context_bar::{BarAsk, BarFacts, BarPress};
use quantick_drawings::position_edit::{PositionAsk, PositionDefault};
use quantick_drawings::{ChartPoint, DrawingTool, Drawings, GlyphSize, NullPresetHost};

use crate::drawing_chrome::{Intent, SavedDefault};

/// Where the bar was drawn this frame.
const PLACED_AT: Px = Px::new(100.0, 50.0);

/// A finished object of `tool_id`, placed one point at a time.
fn placed(tool_id: &str) -> Drawing {
    let mut drawings = Drawings::default();
    let tool = DrawingTool::by_id(tool_id).expect("a registered tool");
    for step in 0..tool.required_points() {
        let step = step as f32;
        let point = ChartPoint::at_time(1.0 + step, 100.0 - f64::from(step), None);
        drawings.place(tool, point);
    }
    drawings
        .items()
        .first()
        .cloned()
        .expect("the tool finished")
}

fn press(press: BarPress) -> BarAsk {
    BarAsk {
        press: Some(press),
        ..BarAsk::default()
    }
}

/// Fold `ask` over `drawing` with the bar showing `facts`.
fn fold_with(bar: &mut BarState, ask: &BarAsk, drawing: &Drawing, facts: &BarFacts) -> BarFold {
    let host = NullPresetHost;
    bar.fold_press(BarPressed {
        ask,
        drawing,
        facts,
        placed_at: PLACED_AT,
        presets: PresetContext::new(&host as &dyn PresetHost, Default::default()),
    })
}

/// Fold `ask` over `drawing` with the bar showing the drawing as it is.
fn fold(bar: &mut BarState, ask: &BarAsk, drawing: &Drawing) -> BarFold {
    fold_with(
        bar,
        ask,
        drawing,
        &BarFacts::of(drawing, None, false, false),
    )
}

#[test]
fn a_grip_drag_parks_the_bar_at_its_drawn_position_plus_the_delta() {
    let mut bar = BarState::default();
    let ask = BarAsk {
        drag_delta: Px::new(10.0, -5.0),
        ..BarAsk::default()
    };
    fold(&mut bar, &ask, &placed("trend-line"));
    assert_eq!(bar.manual(), Some(Px::new(110.0, 45.0)));
}

#[test]
fn a_reset_press_forgets_the_parked_position_and_ignores_the_drag() {
    let mut bar = BarState::default();
    bar.set_manual(Px::new(1.0, 1.0));
    let ask = BarAsk {
        reset_position: true,
        drag_delta: Px::new(10.0, -5.0),
        ..BarAsk::default()
    };
    fold(&mut bar, &ask, &placed("trend-line"));
    assert_eq!(bar.manual(), None, "the placement goes back to the rule");
}

#[test]
fn an_edit_press_hands_back_the_drawing_with_the_bars_style_and_glyph_size() {
    let drawing = placed("arrow-mark-up");
    let mut facts = BarFacts::of(&drawing, None, false, false);
    facts.style.width_px = 7.0;
    let size = facts.glyph_size.expect("a glyph tool");
    facts.glyph_size = Some(GlyphSize { px: 40.0, ..size });
    let ask = BarAsk {
        restyled: true,
        ..BarAsk::default()
    };
    let fold = fold_with(&mut BarState::default(), &ask, &drawing, &facts);
    assert!(fold.actions.edited, "the applier coalesces the edit");
    let edited = fold.ask.edited.expect("the edited copy");
    assert_eq!(edited.style, facts.style);
    assert_eq!(
        drawing.tool.glyph_size(&edited).map(|size| size.px),
        Some(40.0)
    );
    assert_eq!(edited.id, drawing.id, "a copy of the same object");
}

#[test]
fn the_gear_asks_open_settings_then_a_fresh_placement_in_that_order() {
    let fold = fold(
        &mut BarState::default(),
        &press(BarPress::OpenSettings),
        &placed("trend-line"),
    );
    assert!(matches!(
        fold.intents.as_slice(),
        [
            Intent::OpenSettings,
            Intent::SelectionChanged { changed: false }
        ]
    ));
    assert_eq!(fold.ask, DrawingChromeAsk::default());
}

#[test]
fn draw_again_asks_for_the_same_tool_and_ends_the_inline_edit() {
    let drawing = placed("trend-line");
    let fold = fold(
        &mut BarState::default(),
        &press(BarPress::DrawAgain),
        &drawing,
    );
    assert_eq!(fold.ask.draw_again, Some(drawing.tool));
    assert!(matches!(
        fold.intents.as_slice(),
        [Intent::RepeatEndsInline]
    ));
}

#[test]
fn a_duplicate_press_asks_for_a_copy() {
    let fold = fold(
        &mut BarState::default(),
        &press(BarPress::Duplicate),
        &placed("trend-line"),
    );
    assert!(fold.ask.duplicate);
    assert!(fold.intents.is_empty());
}

#[test]
fn a_position_save_press_writes_the_tools_default_through_the_ask() {
    let ask = BarAsk {
        position: Some(PositionAsk::Default(PositionDefault::Save)),
        ..BarAsk::default()
    };
    let fold = fold(&mut BarState::default(), &ask, &placed("long-position"));
    assert!(matches!(
        fold.ask.saved_default,
        Some(SavedDefault::OneTool(_))
    ));
    assert!(!fold.ask.presets.is_empty(), "the bank writes ride the ask");
    assert!(
        !fold.actions.edited,
        "a default is not an edit of the object"
    );
}

/// These presses are the applier's alone: the fold asks nothing else.
#[test]
fn lock_hide_and_delete_presses_become_inspector_actions() {
    let drawing = placed("trend-line");
    for (row, pressed, carried) in [
        (
            "lock",
            BarPress::ToggleLock,
            (|actions| actions.toggle_lock) as fn(InspectorActions) -> bool,
        ),
        ("hide", BarPress::ToggleHidden, |actions| {
            actions.toggle_hidden
        }),
        ("delete", BarPress::Delete, |actions| actions.delete),
    ] {
        let fold = fold(&mut BarState::default(), &press(pressed), &drawing);
        assert!(carried(fold.actions), "{row}: the applier gets the press");
        assert_eq!(fold.ask, DrawingChromeAsk::default(), "{row}");
        assert!(fold.intents.is_empty(), "{row}");
    }
}

#[test]
fn a_frame_without_a_press_folds_to_nothing() {
    let mut bar = BarState::default();
    let fold = fold(&mut bar, &BarAsk::default(), &placed("trend-line"));
    assert_eq!(fold.ask, DrawingChromeAsk::default());
    assert!(fold.intents.is_empty());
    assert!(!fold.actions.edited && !fold.actions.delete);
    assert_eq!(bar.manual(), None, "no drag parks nothing");
}
