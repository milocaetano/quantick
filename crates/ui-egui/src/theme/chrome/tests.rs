use super::*;
#[test]
fn builtins_preserve_main_default_typography_and_spacing() {
    // egui 0.29's defaults, written out: 0.33 raised the text sizes (#7521)
    // and later releases the spacing, so `Style::default()` no longer is them.
    use egui::{FontFamily::Monospace, FontFamily::Proportional, FontId, TextStyle};
    let text_styles: std::collections::BTreeMap<_, _> = [
        (TextStyle::Small, FontId::new(9.0, Proportional)),
        (TextStyle::Body, FontId::new(12.5, Proportional)),
        (TextStyle::Button, FontId::new(12.5, Proportional)),
        (TextStyle::Heading, FontId::new(18.0, Proportional)),
        (TextStyle::Monospace, FontId::new(12.0, Monospace)),
    ]
    .into();
    for builtin in quantick_appearance::Builtin::ALL {
        let ctx = egui::Context::default();
        let mut state = quantick_appearance::Appearance::default();
        state.apply(builtin.source()).unwrap();
        super::super::sync(&ctx, &state);
        let style = ctx.global_style();
        assert_eq!(style.text_styles, text_styles);
        // 0.31 counts the 1-point stroke inside the frame (#5575): 5 + 1 is
        // 0.29's 6-point window and menu margin.
        assert_eq!(style.visuals.window_stroke.width, 1.0);
        let mut scroll = egui::style::ScrollStyle::floating();
        scroll.fade.strength = 0.0;
        scroll.kinetic.rubber_band = false;
        let historical = egui::style::Spacing {
            item_spacing: egui::vec2(8.0, 3.0),
            window_margin: egui::Margin::same(5),
            menu_margin: egui::Margin::same(5),
            button_padding: egui::vec2(4.0, 1.0),
            indent: 18.0,
            interact_size: egui::vec2(40.0, 18.0),
            slider_width: 100.0,
            slider_rail_height: 8.0,
            combo_width: 100.0,
            text_edit_width: 280.0,
            extra_text_line_spacing: 0.0,
            icon_width: 14.0,
            icon_width_inner: 8.0,
            icon_spacing: 4.0,
            default_area_size: egui::vec2(600.0, 400.0),
            tooltip_width: 500.0,
            menu_width: 400.0,
            menu_spacing: 2.0,
            combo_height: 200.0,
            scroll,
            indent_ends_with_horizontal_line: false,
        };
        assert_eq!(style.spacing, historical);
        assert_eq!(style.animation_time, 1.0 / 12.0);
    }
}
#[test]
fn dark_widget_colors_match_historical_toolkit_defaults_and_custom_colors_apply() {
    let ctx = egui::Context::default();
    apply(&ctx);
    let historical = egui::Visuals::dark();
    let current = ctx.global_style().visuals.clone();
    // 0.29's code background: 0.38's `CodeVisuals::dark()` moved to gray 48.
    assert_eq!(current.code.bg_color, egui::Color32::from_gray(64));
    assert_eq!(current.warn_fg_color, historical.warn_fg_color);
    assert_eq!(current.error_fg_color, historical.error_fg_color);
    assert_eq!(current.text_cursor.stroke, historical.text_cursor.stroke);
    assert_eq!(current.window_shadow, historical.window_shadow);
    assert_eq!(current.popup_shadow, historical.popup_shadow);
    assert_eq!(
        current.widgets.active.bg_stroke,
        historical.widgets.active.bg_stroke
    );
    assert_eq!(
        current.widgets.open.bg_stroke,
        historical.widgets.open.bg_stroke
    );
    assert_eq!(
        current.widgets.noninteractive.weak_bg_fill,
        historical.widgets.noninteractive.weak_bg_fill
    );
    let mut appearance = quantick_appearance::Appearance::default();
    appearance.apply("version = 1\nname = 'Custom'\n[colors]\nwidget_cursor = '#12345680'\nwidget_shadow = '#789ABC40'\n[typography.body]\nsize = 25").unwrap();
    crate::theme::sync(&ctx, &appearance);
    let palette = crate::theme::get(&ctx);
    assert_eq!(
        ctx.global_style().visuals.text_cursor.stroke.color,
        palette.widget_cursor()
    );
    assert_eq!(
        ctx.global_style().visuals.window_shadow.color,
        palette.widget_shadow()
    );
    assert_eq!(ctx.global_style().spacing.interact_size.y, 36.0);
}
#[test]
fn a_press_that_turns_into_a_drag_outside_a_field_takes_its_focus() {
    use crate::panel_test_support::{ShowInRoot as _, TestPass as _};
    let pointer = |pos: egui::Pos2, pressed: Option<bool>| {
        let mut events = vec![egui::Event::PointerMoved(pos)];
        if let Some(pressed) = pressed {
            events.push(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
        }
        events
    };
    // Press far from the field, drag past the click distance, release.
    let gesture = [
        Vec::new(),
        pointer(egui::pos2(300.0, 300.0), Some(true)),
        pointer(egui::pos2(360.0, 360.0), None),
        pointer(egui::pos2(360.0, 360.0), Some(false)),
    ];
    for (pinned, focused_after) in [(true, false), (false, true)] {
        let ctx = egui::Context::default();
        apply(&ctx);
        if !pinned {
            ctx.options_mut(|o| o.input_options = egui::InputOptions::default());
        }
        let mut text = String::from("2");
        let mut field = None;
        for (pass, events) in gesture.iter().enumerate() {
            let input = egui::RawInput {
                events: events.clone(),
                ..Default::default()
            };
            let _ = ctx.test_pass(input, |ctx| {
                egui::CentralPanel::default().show_in_root(ctx, |ui| {
                    let response = ui.add(egui::TextEdit::singleline(&mut text).id_salt("qty"));
                    if pass == 0 {
                        response.request_focus();
                    }
                    field = Some(response.id);
                });
            });
        }
        let field = field.unwrap();
        assert_eq!(
            ctx.memory(|m| m.has_focus(field)),
            focused_after,
            "pinned to presses: {pinned}"
        );
    }
}
