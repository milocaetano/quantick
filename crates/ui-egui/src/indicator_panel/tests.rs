use super::*;
use crate::event_test_support::key_press;
use crate::panel_test_support::TestPass as _;

fn plot(title: &str) -> PlotSpec {
    PlotSpec {
        id: quantick_indicators::PlotId::new(0),
        title: title.to_owned(),
        style: quantick_indicators::PlotStyle::Line,
        base_color: Rgba8::opaque(0x26, 0xA6, 0x9A),
        width: 1.5,
        offset: 0,
        marker: None,
    }
}

type Editor = crate::surfaces::indicator_settings::IndicatorSettingsSurface;

fn editor(slot: u64, title: &str, values: Vec<InputValue>) -> Editor {
    let mut editor = Editor::new(
        Default::default(),
        crate::surfaces::indicator_settings::effects,
    );
    editor.update(Intent::Open {
        target: quantick_chart::indicator_registry::TabSlot {
            workspace: quantick_workspace::lifetime::WorkspaceId(1),
            pane: 1,
            tab: 1,
            side: crate::pane::PaneSide::Flow,
            slot: quantick_chart::indicator_session::SlotId(slot),
        },
        title: title.to_owned(),
        declared: vec![],
        values,
    });
    editor
}

fn open_dialog() -> Editor {
    editor(0, "EMA(9)", vec![InputValue::Int(9)])
}

fn draw(
    ctx: &egui::Context,
    editor: &mut Editor,
    specs: &[InputSpec],
    plots: &[PlotSpec],
    style: &mut StyleOverride,
    presets: Option<&[String]>,
) -> SettingsOutcome {
    let mut outcome = SettingsOutcome::Open;
    editor.with_updates(
        |response| {
            use quantick_ui_model::indicator_settings::Change;
            for crate::surfaces::HostEffect::IndicatorSettings(effects) in response.model_effects {
                for change in effects.changes {
                    outcome = match change {
                        Change::Inputs { commit: true, .. } => SettingsOutcome::Apply,
                        Change::Inputs { .. } => SettingsOutcome::Preview,
                        Change::Style(_) => SettingsOutcome::StyleChanged,
                    };
                }
            }
        },
        |_, session| {
            let label = session.state().dialog().unwrap().title.clone();
            session.update(Intent::ObserveTarget {
                valid: true,
                label,
                has_style: !plots.is_empty(),
            });
            let intent = super::draw(ctx, session, specs, plots, style, presets);
            session.update(intent);
        },
    );
    if editor.model_state.dialog().is_none() {
        SettingsOutcome::Close
    } else {
        outcome
    }
}

fn painted_dialog(
    ctx: &egui::Context,
    dialog: &mut Editor,
    specs: &[InputSpec],
    plots: &[PlotSpec],
    style: &mut StyleOverride,
) -> String {
    let mut text = String::new();
    for _ in 0..2 {
        let output = ctx.test_pass(egui::RawInput::default(), |ctx| {
            draw(ctx, dialog, specs, plots, style, None);
        });
        text.clear();
        for shape in output.shapes {
            if let egui::epaint::Shape::Text(galley) = shape.shape {
                text.push_str(galley.galley.text());
                text.push(' ');
            }
        }
    }
    text
}

/// Criterion 2: the Style tab exists when there are plots to style, and
/// does not exist when there are none — a tab that opens onto nothing is a
/// promise the dialog cannot keep.
#[test]
fn the_style_tab_appears_only_for_an_indicator_that_declares_plots() {
    let ctx = egui::Context::default();
    let specs = [int_spec()];

    let mut with_plots = open_dialog();
    let mut style = StyleOverride::default();
    let text = painted_dialog(&ctx, &mut with_plots, &specs, &[plot("ema")], &mut style);
    assert!(text.contains("Inputs") && text.contains("Style"), "{text}");

    let mut without = open_dialog();
    let text = painted_dialog(&ctx, &mut without, &specs, &[], &mut style);
    assert!(!text.contains("Style"), "no plots, no Style tab: {text}");
}

/// Entering and leaving a number types nothing; typing is read back.
#[test]
fn a_number_keeps_its_exact_value_until_it_is_typed_over() {
    // Max, step, the Tabs that reach the number, what is typed, what is kept.
    for (max, step, tabs, typed, kept) in [
        (Some(1.0), None, 2, "", 0.123456),
        (None, None, 1, "", 0.123456),
        (Some(1.0), Some(0.1), 2, "0.6", 0.6),
    ] {
        let (name, title, options, min) = ("x".into(), "X".into(), Vec::new(), Some(0.0));
        #[rustfmt::skip]
        let spec = InputSpec::Float { name, title, default: kept, min, max, step, options };
        let (ctx, applied) = (egui::Context::default(), InputValue::Float(0.123456));
        let mut value = applied.clone();
        let mut events = vec![key_press(egui::Key::Tab); tabs];
        events.extend([egui::Event::Text(typed.into()), key_press(egui::Key::Enter)]);
        for event in events.into_iter().map(Some).chain([None, None]) {
            let events = event.into_iter().collect();
            #[rustfmt::skip]
            let _ = ctx.panel_pass(egui::RawInput { events, ..Default::default() }, |ui| {
                input_row(ui, &spec, &mut value, &applied, egui::SliderClamping::Edits);
            });
        }
        assert_eq!(
            value,
            InputValue::Float(kept),
            "max {max:?} step {step:?} typed {typed:?}"
        );
    }
}

/// The dialog opens in the centre, fully on screen.
///
/// It used to land in the bottom-left corner to keep clear of the chart,
/// which read as a window opening somewhere unrelated to the click; the
/// trader asked for the centre (2026-11-08). A trader who wants the
/// preview uncovered drags it once and it reopens there. Computed from
/// the live window, because a fixed point is the centre of one size only.
#[test]
fn the_dialog_opens_centred_and_on_screen() {
    for size in [egui::vec2(1700.0, 950.0), egui::vec2(900.0, 560.0)] {
        let ctx = egui::Context::default();
        let mut dialog = open_dialog();
        let specs = [int_spec()];
        let plots = [plot("ema")];
        let mut style = StyleOverride::default();
        let id = egui::Id::unique((
            "indicator-settings",
            dialog.model_state.target().unwrap().slot.0,
        ));
        // Enough frames for the window's size, and so its centring, to
        // settle.
        for _ in 0..6 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), size)),
                ..egui::RawInput::default()
            };
            let _ = ctx.test_pass(input, |ctx| {
                draw(ctx, &mut dialog, &specs, &plots, &mut style, None);
            });
        }
        // The window's own rect, not the painted shapes: egui draws a drop
        // shadow whose bounding box spills past the frame.
        let rect = ctx
            .memory(|memory| memory.area_rect(id))
            .expect("the dialog was laid out");

        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
        assert!(
            screen.contains_rect(rect),
            "{size:?}: the buttons must be on screen ({rect:?})"
        );
        assert!(
            rect.center().distance(screen.center()) < 2.0,
            "{size:?}: it opens centred, not in a corner ({rect:?})"
        );
    }
}

/// Escape gets out — a trader UX finding, not a nicety.
///
/// The dialog can now be opened by a double click aimed at the chart, and
/// while one of its fields holds the keyboard the app's trading shortcuts
/// are suppressed by design. Without a key that closes it, the way out is
/// to find and hit a button, which is the wrong thing to be doing when the
/// reason you want out is the tape. Escape is Close, so it also reverts a
/// pending preview.
#[test]
fn escape_closes_the_dialog() {
    let ctx = egui::Context::default();
    let mut dialog = open_dialog();
    let specs = [int_spec()];
    let mut style = StyleOverride::default();

    let _ = ctx.test_pass(egui::RawInput::default(), |ctx| {
        let outcome = draw(ctx, &mut dialog, &specs, &[], &mut style, None);
        assert!(matches!(outcome, SettingsOutcome::Open), "nothing pressed");
    });

    let mut input = egui::RawInput::default();
    input.events.push(key_press(egui::Key::Escape));
    let mut closed = false;
    let _ = ctx.test_pass(input, |ctx| {
        closed = matches!(
            draw(ctx, &mut dialog, &specs, &[], &mut style, None),
            SettingsOutcome::Close
        );
    });
    assert!(closed, "Escape is the way out");
}

fn int_spec() -> InputSpec {
    InputSpec::Int {
        name: "length".to_owned(),
        title: "Length".to_owned(),
        default: 9,
        min: Some(1),
        max: None,
        step: None,
        options: Vec::new(),
    }
}

fn stepped_float(title: &str) -> InputSpec {
    InputSpec::Float {
        name: "x".to_owned(),
        title: title.to_owned(),
        default: 0.1,
        min: Some(0.0),
        max: Some(0.5),
        step: Some(0.05),
        options: Vec::new(),
    }
}

/// A stepped slider snaps a value that is not on its grid the moment it
/// first draws, and reports that as `changed`. Without the settle frame
/// the dialog opened already announcing a preview nobody asked for —
/// this test fails with `Preview` on frame 0 if that regresses.
#[test]
fn first_frame_widget_normalization_is_not_a_preview() {
    let specs = vec![stepped_float("Advanced: min bar body (×ATR)")];
    let mut dialog = editor(7, "Copilot", vec![InputValue::Float(0.123)]);
    let ctx = egui::Context::default();
    for frame in 0..2 {
        let _ = ctx.test_pass(egui::RawInput::default(), |ctx| {
            let outcome = draw(
                ctx,
                &mut dialog,
                &specs,
                &[],
                &mut StyleOverride::default(),
                None,
            );
            assert!(
                !matches!(outcome, SettingsOutcome::Preview),
                "frame {frame}: widget normalization must not announce a preview"
            );
        });
    }
    assert!(
        dialog.model_state.dialog().unwrap().settled,
        "the first frame settles the dialog"
    );
    assert_eq!(
        dialog.model_state.dialog().unwrap().draft,
        dialog.model_state.dialog().unwrap().committed,
        "whatever the widgets normalized became the baseline"
    );
}

fn text_rects(output: &egui::FullOutput, needle: &str) -> Vec<egui::Rect> {
    output
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::epaint::Shape::Text(t) if t.galley.text() == needle => {
                Some(t.galley.rect.translate(t.pos.to_vec2()))
            }
            _ => None,
        })
        .collect()
}

fn click(pos: egui::Pos2, button: egui::PointerButton) -> Vec<egui::Event> {
    let modifiers = egui::Modifiers::NONE;
    vec![
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button,
            pressed: true,
            modifiers,
        },
        egui::Event::PointerButton {
            pos,
            button,
            pressed: false,
            modifiers,
        },
    ]
}

fn pass_presets(
    ctx: &egui::Context,
    names: &[String],
    events: Vec<egui::Event>,
) -> (egui::FullOutput, SettingsOutcome) {
    let (mut draft, mut outcome) = (String::new(), SettingsOutcome::Open);
    let input = egui::RawInput {
        events,
        ..Default::default()
    };
    let out = ctx.panel_pass(input, |ui| {
        preset_row(ui, 1, names, &None, &mut draft, &mut outcome);
    });
    (out, outcome)
}

fn open_presets(ctx: &egui::Context, names: &[String]) -> egui::FullOutput {
    let (first, _) = pass_presets(ctx, names, vec![]);
    let combo = text_rects(&first, "custom")[0].center();
    let _ = pass_presets(ctx, names, click(combo, egui::PointerButton::Primary));
    pass_presets(ctx, names, vec![]).0
}

#[test]
fn preset_delete_control_is_visible_confirms_without_loading_and_works_without_mouse() {
    let names = vec!["fast".to_owned(), "slow".to_owned()];
    let ctx = egui::Context::default();
    let open = open_presets(&ctx, &names);
    let default_y = text_rects(&open, DEFAULT_PRESET)[0].center().y;
    let trash = text_rects(&open, icons::TRASH);
    assert_eq!(trash.len(), names.len(), "one delete button per preset");
    assert!(trash.iter().all(|r| (r.center().y - default_y).abs() > 4.0));

    for (case, via_button, confirm) in [
        ("button_confirm", true, true),
        ("button_keep", true, false),
        ("right_click_confirm", false, true),
    ] {
        let ctx = egui::Context::default();
        let open = open_presets(&ctx, &names);
        let (pos, btn) = if via_button {
            (
                text_rects(&open, icons::TRASH)[0].center(),
                egui::PointerButton::Primary,
            )
        } else {
            (
                text_rects(&open, "fast")[0].center(),
                egui::PointerButton::Secondary,
            )
        };
        let (_, ask_out) = pass_presets(&ctx, &names, click(pos, btn));
        assert_eq!(ask_out, SettingsOutcome::Open, "{case}: no load on ask");
        let (settled, _) = pass_presets(&ctx, &names, vec![]);
        assert!(text_rects(&settled, icons::TRASH).is_empty(), "{case}");
        assert_eq!(text_rects(&settled, "Delete \"fast\"?").len(), 1, "{case}");
        let answer = text_rects(&settled, if confirm { "Delete" } else { "Keep" })[0].center();
        let (_, end_out) = pass_presets(&ctx, &names, click(answer, egui::PointerButton::Primary));
        let want = if confirm {
            SettingsOutcome::DeletePreset("fast".into())
        } else {
            SettingsOutcome::Open
        };
        assert_eq!(end_out, want, "{case}");
        let (after, _) = pass_presets(&ctx, &names, vec![]);
        assert!(text_rects(&after, "Delete \"fast\"?").is_empty(), "{case}");
    }

    let (ctx, one) = (egui::Context::default(), vec!["fast".to_owned()]);
    let _ = pass_presets(&ctx, &one, vec![]);
    for key in [egui::Key::Tab, egui::Key::Enter] {
        let _ = pass_presets(&ctx, &one, vec![key_press(key)]);
    }
    assert!(!text_rects(&pass_presets(&ctx, &one, vec![]).0, icons::TRASH).is_empty());
    for _ in 0..3 {
        let _ = pass_presets(&ctx, &one, vec![key_press(egui::Key::Tab)]);
    }
    let (asked, ask_out) = pass_presets(&ctx, &one, vec![key_press(egui::Key::Enter)]);
    assert_eq!(ask_out, SettingsOutcome::Open, "keyboard ask must not load");
    assert_eq!(text_rects(&asked, "Delete \"fast\"?").len(), 1);
    let mut deleted = false;
    for _ in 0..6 {
        let _ = pass_presets(&ctx, &one, vec![key_press(egui::Key::Tab)]);
        let delete_pos = text_rects(&pass_presets(&ctx, &one, vec![]).0, "Delete")[0].center();
        if ctx
            .memory(|m| m.focused())
            .and_then(|id| ctx.read_response(id))
            .is_some_and(|r| r.rect.contains(delete_pos))
        {
            let (_, out) = pass_presets(&ctx, &one, vec![key_press(egui::Key::Enter)]);
            deleted = out == SettingsOutcome::DeletePreset("fast".into());
            break;
        }
    }
    assert!(deleted, "Tab + Enter must confirm Delete without a mouse");
}
