use super::*;
use crate::panel_test_support::TestPass as _;
use crate::surfaces::Surface;
use crate::toolbar::ToolbarAction;
use quantick_stores::script_library::{ScriptEditorAction, ScriptEntry, ScriptOrigin};
use std::time::Instant;
fn frame(
    surface: &mut IndicatorPickerSurface,
    ctx: &egui::Context,
    events: Vec<egui::Event>,
    size: egui::Vec2,
) -> (egui::FullOutput, SurfaceResponse) {
    frame_with_entries(surface, ctx, events, size, &[], &[])
}
fn frame_with_entries(
    surface: &mut IndicatorPickerSurface,
    ctx: &egui::Context,
    events: Vec<egui::Event>,
    size: egui::Vec2,
    entries: &[ActiveEntry],
    scripts: &[ScriptEntry],
) -> (egui::FullOutput, SurfaceResponse) {
    let mut response = SurfaceResponse::default();
    let output = ctx.test_pass(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events,
            ..Default::default()
        },
        |ctx| {
            let env = SurfaceEnv::quiet(Instant::now());
            surface.update(Intent::Refresh {
                target: (0, 0),
                scripts: scripts.to_vec(),
                active: entries.to_vec(),
            });
            response = surface.draw(ctx, &env);
        },
    );
    (output, response)
}
fn text_rect(output: &egui::FullOutput, needle: &str) -> Option<egui::Rect> {
    output.shapes.iter().find_map(|shape| match &shape.shape {
        egui::epaint::Shape::Text(text) if text.galley.text() == needle => {
            Some(text.galley.rect.translate(text.pos.to_vec2()))
        }
        _ => None,
    })
}
#[test]
fn registered_hook_opens_before_paint_and_captures_the_next_frame() {
    let ctx = egui::Context::default();
    let mut registry = crate::surfaces::Surfaces::default();
    quantick_feed::hooks::captured::set_on_this_thread(Some(&[("QUANTICK_INDICATOR_PICKER", "1")]));
    let _ = ctx.test_pass(egui::RawInput::default(), |ctx| {
        registry.capture_keyboard(ctx);
        assert!(
            registry
                .indicator_picker
                .model_state
                .picker
                .target
                .is_none()
        );
        registry.draw_all(ctx, &SurfaceEnv::quiet(Instant::now()));
        assert_eq!(
            registry.indicator_picker.model_state.picker.target,
            Some((0, 0))
        );
        assert!(!registry.indicator_picker.model_state.focus_requested);
    });
    quantick_feed::hooks::captured::set_on_this_thread(None);
    let _ = ctx.test_pass(
        egui::RawInput {
            events: vec![egui::Event::Text("ema".into())],
            ..Default::default()
        },
        |ctx| {
            registry.capture_keyboard(ctx);
            assert!(ctx.input(|input| input.events.is_empty()));
            registry.draw_all(ctx, &SurfaceEnv::quiet(Instant::now()));
        },
    );
    assert_eq!(registry.indicator_picker.model_state.picker.query, "ema");
    registry.indicator_picker.update(Intent::Close);
    let _ = ctx.test_pass(
        egui::RawInput {
            events: vec![egui::Event::Text("free".into())],
            ..Default::default()
        },
        |ctx| {
            registry.capture_keyboard(ctx);
            assert!(ctx.input(|input| {
                input
                    .events
                    .iter()
                    .any(|event| matches!(event, egui::Event::Text(text) if text == "free"))
            }));
        },
    );
}
#[test]
fn picker_focuses_search_filters_and_escape_dismisses_at_compact_size() {
    let ctx = egui::Context::default();
    let mut surface = IndicatorPickerSurface::new(View::default(), effects);
    surface.model_state.picker.open((0, 0));
    let size = egui::vec2(600.0, 400.0);
    for _ in 0..3 {
        frame(&mut surface, &ctx, vec![], size);
    }
    frame(
        &mut surface,
        &ctx,
        vec![egui::Event::Text("no-match".into())],
        size,
    );
    assert_eq!(
        surface.model_state.picker.query, "no-match",
        "search owns keyboard focus"
    );
    let (output, _) = frame(&mut surface, &ctx, vec![], size);
    assert!(text_rect(&output, "No indicators match your search.").is_some());
    frame(
        &mut surface,
        &ctx,
        vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
        size,
    );
    assert!(surface.model_state.picker.target.is_none());
}
/// A held Shift or Ctrl, as egui-winit sends it (the modifier state plus the
/// key's own repeated press), neither closes the picker nor takes its search.
#[test]
fn picker_stays_open_and_searchable_under_held_shift_and_ctrl() {
    let ctx = egui::Context::default();
    let mut surface = IndicatorPickerSurface::new(View::default(), effects);
    surface.model_state.picker.open((0, 0));
    let size = egui::vec2(600.0, 400.0);
    for _ in 0..3 {
        frame(&mut surface, &ctx, vec![], size);
    }
    let held = [
        (egui::Key::ShiftLeft, egui::Modifiers::SHIFT),
        (egui::Key::ControlLeft, egui::Modifiers::CTRL),
    ];
    for (key, modifiers) in held {
        let event = |pressed, modifiers| egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed,
            repeat: false,
            modifiers,
        };
        for _ in 0..4 {
            let events = vec![
                egui::Event::ModifiersChanged(modifiers),
                event(true, modifiers),
            ];
            frame(&mut surface, &ctx, events, size);
            assert!(
                surface.model_state.picker.target.is_some(),
                "{key:?} closed it"
            );
        }
        let none = egui::Modifiers::NONE;
        frame(
            &mut surface,
            &ctx,
            vec![egui::Event::ModifiersChanged(none), event(false, none)],
            size,
        );
    }
    frame(
        &mut surface,
        &ctx,
        vec![egui::Event::Text("ema".into())],
        size,
    );
    assert_eq!(
        surface.model_state.picker.query, "ema",
        "search kept the keys"
    );
}
#[test]
fn filtered_native_click_returns_original_toolbar_action() {
    let ctx = egui::Context::default();
    let mut surface = IndicatorPickerSurface::new(View::default(), effects);
    surface.model_state.picker.open((0, 0));
    surface.model_state.picker.query = "cVd".into();
    let size = egui::vec2(1000.0, 700.0);
    let mut output = frame(&mut surface, &ctx, vec![], size).0;
    for _ in 0..3 {
        output = frame(&mut surface, &ctx, vec![], size).0;
    }
    assert!(text_rect(&output, "EMA(9) on close").is_none());
    let at = text_rect(&output, "CVD pane")
        .expect("filtered row visible")
        .center();
    let pointer = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(
        &mut surface,
        &ctx,
        vec![egui::Event::PointerMoved(at), pointer(true)],
        size,
    );
    let (_, response) = frame(&mut surface, &ctx, vec![pointer(false)], size);
    assert_eq!(
        response.late().indicator_actions,
        vec![ToolbarAction::AddNative("native.cvd")]
    );
    assert!(surface.model_state.picker.target.is_none());
}
#[test]
fn picker_custom_close_dismisses_and_header_and_results_align_left() {
    let ctx = egui::Context::default();
    let mut surface = IndicatorPickerSurface::new(View::default(), effects);
    surface.model_state.picker.open((0, 0));
    let size = egui::vec2(1000.0, 700.0);
    let mut output = frame(&mut surface, &ctx, vec![], size).0;
    for _ in 0..3 {
        output = frame(&mut surface, &ctx, vec![], size).0;
    }
    let title = text_rect(&output, "Indicators").unwrap();
    let category = text_rect(&output, "All indicators").unwrap();
    let ema = text_rect(&output, "EMA(9) on close").unwrap();
    let cvd = text_rect(&output, "CVD pane").unwrap();
    assert!((title.left() - category.left()).abs() < 12.0);
    assert!((ema.left() - cvd.left()).abs() < 1.0);
    let at = text_rect(&output, icons::X).unwrap().center();
    for pressed in [true, false] {
        frame(&mut surface, &ctx, click(at, pressed), size);
    }
    assert!(surface.model_state.picker.target.is_none());
}
/// Off the window: the scrim, which covers the rest of the app.
const OUTSIDE: egui::Pos2 = egui::pos2(20.0, 20.0);
#[test]
fn clicking_outside_the_picker_dismisses_it_without_an_action() {
    let ctx = egui::Context::default();
    let mut surface = IndicatorPickerSurface::new(View::default(), effects);
    surface.model_state.picker.open((0, 0));
    let size = egui::vec2(1000.0, 700.0);
    for _ in 0..3 {
        frame(&mut surface, &ctx, vec![], size);
    }
    frame(&mut surface, &ctx, click(OUTSIDE, true), size);
    let (_, response) = frame(&mut surface, &ctx, click(OUTSIDE, false), size);
    assert!(surface.model_state.picker.target.is_none());
    assert!(response.late().indicator_actions.is_empty());
}
/// A press on the scrim that is no click leaves the picker open, and the
/// window has to stay above the scrim or the trader holds a modal nothing
/// can reach.
#[test]
fn a_drag_on_the_scrim_leaves_the_window_reachable() {
    let ctx = egui::Context::default();
    let mut surface = IndicatorPickerSurface::new(View::default(), effects);
    surface.model_state.picker.open((0, 0));
    let size = egui::vec2(1000.0, 700.0);
    let mut output = frame(&mut surface, &ctx, vec![], size).0;
    for _ in 0..3 {
        output = frame(&mut surface, &ctx, vec![], size).0;
    }
    let row = text_rect(&output, "CVD pane").unwrap().center();
    let away = OUTSIDE + egui::vec2(60.0, 60.0);
    frame(&mut surface, &ctx, click(OUTSIDE, true), size);
    frame(
        &mut surface,
        &ctx,
        vec![egui::Event::PointerMoved(away)],
        size,
    );
    frame(&mut surface, &ctx, click(away, false), size);
    frame(&mut surface, &ctx, vec![], size);
    assert!(
        surface.model_state.picker.target.is_some(),
        "a drag is not a dismissal"
    );
    frame(&mut surface, &ctx, click(row, true), size);
    let (_, response) = frame(&mut surface, &ctx, click(row, false), size);
    assert_eq!(
        response.late().indicator_actions,
        vec![ToolbarAction::AddNative("native.cvd")]
    );
}
fn click(at: egui::Pos2, pressed: bool) -> Vec<egui::Event> {
    vec![
        egui::Event::PointerMoved(at),
        egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        },
    ]
}
#[test]
fn picker_active_controls_preserve_slot_actions_and_error_stale_status() {
    for (icon, expected) in [
        (icons::EYE_SLASH, ToolbarAction::ToggleIndicatorHidden(17)),
        (icons::GEAR, ToolbarAction::OpenIndicatorSettings(17)),
        (icons::TRASH, ToolbarAction::RemoveIndicator(17)),
    ] {
        let ctx = egui::Context::default();
        let mut surface = IndicatorPickerSurface::new(View::default(), effects);
        surface.model_state.picker.open((0, 0));
        surface.model_state.picker.category = Category::Active;
        let entries = [
            ActiveEntry {
                slot: 17,
                label: "Failed script".into(),
                hidden: false,
                errored: true,
                stale: false,
            },
            ActiveEntry {
                slot: 18,
                label: "Stale script".into(),
                hidden: false,
                errored: false,
                stale: true,
            },
        ];
        let size = egui::vec2(1000.0, 700.0);
        let mut output = frame_with_entries(&mut surface, &ctx, vec![], size, &entries, &[]).0;
        for _ in 0..3 {
            output = frame_with_entries(&mut surface, &ctx, vec![], size, &entries, &[]).0;
        }
        assert!(text_rect(&output, icons::WARNING_CIRCLE).is_some());
        assert!(text_rect(&output, icons::WARNING).is_some());
        let at = text_rect(&output, icon).unwrap().center();
        frame_with_entries(&mut surface, &ctx, click(at, true), size, &entries, &[]);
        let (_, response) =
            frame_with_entries(&mut surface, &ctx, click(at, false), size, &entries, &[]);
        assert_eq!(response.late().indicator_actions, vec![expected]);
    }
}
/// The code icon shows on the hovered script row and only opens the source;
/// Enter and Ctrl+Enter reach the same two asks from the keyboard.
#[test]
fn script_row_code_icon_opens_source_and_keys_add_or_open() {
    let scripts = [ScriptEntry {
        name: "zz-probe.pine".into(),
        origin: ScriptOrigin::Embedded("plot(close)"),
    }];
    let size = egui::vec2(1000.0, 700.0);
    let open = |surface: &mut IndicatorPickerSurface, ctx: &egui::Context| {
        surface.model_state.picker.open((0, 0));
        surface.model_state.picker.query = "zz-probe".into();
        let mut output = None;
        for _ in 0..4 {
            output = Some(frame_with_entries(surface, ctx, vec![], size, &[], &scripts).0);
        }
        output.unwrap()
    };
    let ctx = egui::Context::default();
    let mut surface = IndicatorPickerSurface::new(View::default(), effects);
    let output = open(&mut surface, &ctx);
    let at = text_rect(&output, icons::BRACKETS_CURLY)
        .expect("selected row shows the icon")
        .center();
    frame_with_entries(&mut surface, &ctx, click(at, true), size, &[], &scripts);
    let (_, response) =
        frame_with_entries(&mut surface, &ctx, click(at, false), size, &[], &scripts);
    let late = response.late();
    assert!(late.indicator_actions.is_empty(), "the icon adds nothing");
    assert_eq!(
        late.script_editor_actions,
        vec![ScriptEditorAction::Open {
            id: "zz-probe.pine".into()
        }]
    );
    for (modifiers, adds) in [
        (egui::Modifiers::NONE, true),
        (
            egui::Modifiers {
                ctrl: true,
                command: true,
                ..Default::default()
            },
            false,
        ),
    ] {
        let mut surface = IndicatorPickerSurface::new(View::default(), effects);
        open(&mut surface, &ctx);
        let enter = egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        let (_, response) =
            frame_with_entries(&mut surface, &ctx, vec![enter], size, &[], &scripts);
        let late = response.late();
        assert_eq!(
            late.indicator_actions == vec![ToolbarAction::AddScriptIndicator(0)],
            adds,
            "{modifiers:?}"
        );
        assert_eq!(late.script_editor_actions.is_empty(), adds, "{modifiers:?}");
    }
}
