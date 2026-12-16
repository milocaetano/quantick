use super::*;
use quantick_control_handlers::drawing_magnet::RailMagnetPort as _;

/// egui's held modifiers reach the model's chord: `Shift+F` is *flatten* and
/// arms nothing, `Shift+T` arms the ray, and a held command keeps letters out.
#[test]
fn egui_modifiers_reach_the_shortcut_chord() {
    let ctx = egui::Context::default();
    let mut rail = ToolRail::new_rail();
    let send = |rail: &mut ToolRail, key: egui::Key, modifiers: egui::Modifiers| {
        let event = egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        let input = egui::RawInput {
            events: vec![egui::Event::ModifiersChanged(modifiers), event],
            ..Default::default()
        };
        let _ = ctx.test_pass(input, |ctx| rail.handle_keys(ctx));
        rail.tool().drawing_tool().map(DrawingTool::id)
    };
    assert_eq!(
        send(&mut rail, egui::Key::F, egui::Modifiers::NONE),
        Some("fib-retracement")
    );
    assert_eq!(
        send(&mut rail, egui::Key::F, egui::Modifiers::SHIFT),
        Some("fib-retracement"),
        "Shift+F must arm nothing new"
    );
    assert_eq!(
        send(&mut rail, egui::Key::T, egui::Modifiers::SHIFT),
        Some("ray")
    );
    rail.arm(Tool::Pointer);
    assert_eq!(
        send(&mut rail, egui::Key::R, egui::Modifiers::COMMAND),
        None
    );
}

/// The magnet is a state, not a command: it reads off the rail and it
/// starts off, because a magnet nobody asked for moves marks the trader
/// placed deliberately.
#[test]
fn the_magnet_is_a_rail_toggle_that_starts_off() {
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 900.0));
    let ctx = egui::Context::default();
    let mut rail = ToolRail::new_rail();
    let mut drawings = Drawings::default();
    assert!(!rail.magnet(), "the magnet opens off");

    rail_frame_with(&mut rail, &mut drawings, &ctx, screen, Vec::new());
    let button = rail
        .view
        .magnet_rect
        .expect("the magnet button rendered")
        .center();
    // A click asks; the window answers through `annotate.magnet.set`, the
    // operation that journals, so a hand and a script leave the same event.
    click_at(&mut rail, &mut drawings, &ctx, screen, button);
    assert!(!rail.magnet(), "the rail asks rather than flipping itself");
    assert_eq!(rail.take_magnet_request(), Some(true));
    assert_eq!(rail.take_magnet_request(), None, "one click, one request");
    rail.model_state.switch_rail_magnet(true);
    click_at(&mut rail, &mut drawings, &ctx, screen, button);
    assert_eq!(
        rail.take_magnet_request(),
        Some(false),
        "the same button asks to turn it back off"
    );
}

/// Clicking the tiny star pins the tool: nothing arms, the flyout stays
/// open — the trader is curating the rail, not drawing.
#[test]
fn starring_from_the_flyout_pins_without_arming_or_closing() {
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 900.0));
    let ctx = egui::Context::default();
    let mut rail = ToolRail::new_rail();
    let mut drawings = Drawings::default();
    let members = first_family();
    open_flyout(&mut rail, &mut drawings, &ctx, screen, members);

    let star = rail
        .view
        .flyout_star_rects
        .iter()
        .find_map(|(tool, rect)| (*tool == members[1]).then_some(*rect))
        .expect("every flyout row carries a star");
    click_at(&mut rail, &mut drawings, &ctx, screen, star.center());

    assert!(rail.is_favorite(members[1]), "the star click pinned");
    assert_eq!(rail.tool(), Tool::Pointer, "starring armed nothing");
    assert!(
        rail.model_state.flyout.is_some(),
        "the flyout stayed open to keep curating"
    );
}

/// A click on the row's own icon arms the tool — the star's hit zone
/// must never swallow the natural arming gesture (trader review).
#[test]
fn a_click_on_the_flyout_icon_arms_and_never_stars() {
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 900.0));
    let ctx = egui::Context::default();
    let mut rail = ToolRail::new_rail();
    let mut drawings = Drawings::default();
    let members = first_family();
    open_flyout(&mut rail, &mut drawings, &ctx, screen, members);

    let row = rail
        .flyout_row_rect(members[1])
        .expect("the flyout lists the member");
    let glyph_center = egui::pos2(row.left() + FLYOUT_GLYPH_CENTER_X_PX, row.center().y);
    click_at(&mut rail, &mut drawings, &ctx, screen, glyph_center);

    assert_eq!(
        rail.tool(),
        Tool::Drawing(members[1]),
        "the icon click armed the tool"
    );
    assert!(
        !rail.is_favorite(members[1]),
        "an arming click must never silently star"
    );
}

/// The pinned button arms in one click and never unstars — removal lives
/// only on the flyout star, so using a favorite cannot destroy it.
#[test]
fn the_pinned_button_arms_and_never_unstars() {
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 900.0));
    let ctx = egui::Context::default();
    let mut rail = ToolRail::new_rail();
    let mut drawings = Drawings::default();
    let members = first_family();
    rail.toggle_favorite(members[1]);

    rail_frame_with(&mut rail, &mut drawings, &ctx, screen, Vec::new());
    let pinned = rail
        .view
        .favorite_rects
        .iter()
        .find_map(|(tool, rect)| (*tool == members[1]).then_some(*rect))
        .expect("the favorites section rendered the pin");
    click_at(&mut rail, &mut drawings, &ctx, screen, pinned.center());

    assert_eq!(rail.tool(), Tool::Drawing(members[1]), "one click armed");
    assert!(
        rail.is_favorite(members[1]),
        "arming a favorite must never unstar it"
    );
}

/// The pinned pencil, clicked again while armed, is put down: the hand path
/// reaches `Intent::Pick`, not the idempotent `Arm`.
#[test]
fn clicking_the_armed_pencil_again_puts_it_down() {
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 900.0));
    let ctx = egui::Context::default();
    let mut rail = ToolRail::new_rail();
    let mut drawings = Drawings::default();
    let pencil = DrawingTool::by_id("brush").expect("registered");
    rail.toggle_favorite(pencil);
    rail_frame_with(&mut rail, &mut drawings, &ctx, screen, Vec::new());
    let pinned = rail
        .view
        .favorite_rects
        .iter()
        .find_map(|(tool, rect)| (*tool == pencil).then_some(*rect))
        .expect("the favorites section rendered the pencil");
    click_at(&mut rail, &mut drawings, &ctx, screen, pinned.center());
    assert_eq!(rail.tool(), Tool::Drawing(pencil));
    click_at(&mut rail, &mut drawings, &ctx, screen, pinned.center());
    assert_eq!(rail.tool(), Tool::Pointer);
}

/// Ctrl held alone over the chart opens the favorites beside the pointer;
/// a click on one arms it, even with Ctrl let go before the button, and the
/// popup is gone on the next frame. A clipboard chord never opens it.
///
/// The input is what egui-winit sends for a held Ctrl: the modifier change,
/// a physical `ControlLeft` press, and the OS auto-repeat of that press on
/// every later frame of the hold.
#[test]
fn holding_ctrl_offers_the_favorites_at_the_pointer() {
    const CTRL: egui::Modifiers = egui::Modifiers {
        ctrl: true,
        command: true,
        ..egui::Modifiers::NONE
    };
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 900.0));
    let ctx = egui::Context::default();
    let mut rail = ToolRail::new_rail();
    let mut drawings = Drawings::default();
    let members = first_family();
    rail.toggle_favorite(members[1]);
    let pointer = egui::pos2(500.0, 400.0);
    let mut frame = |rail: &mut ToolRail, time: f64, modifiers: egui::Modifiers, events: Vec<egui::Event>| {
        let ctrl_key = egui::Event::Key {
            key: egui::Key::ControlLeft,
            physical_key: Some(egui::Key::ControlLeft),
            pressed: modifiers.ctrl,
            repeat: false,
            modifiers,
        };
        let input = egui::RawInput {
            screen_rect: Some(screen),
            time: Some(time),
            events: [egui::Event::ModifiersChanged(modifiers), ctrl_key]
                .into_iter()
                .chain(events)
                .collect(),
            ..Default::default()
        };
        let mut manager_open = false;
        let _ = ctx.test_pass(input, |ctx| {
            rail.draw(ctx, &mut drawings, &mut manager_open)
        });
    };
    frame(
        &mut rail,
        0.0,
        CTRL,
        vec![egui::Event::PointerMoved(pointer)],
    );
    assert!(rail.view.popup_rect.is_none(), "a brief Ctrl shows nothing");
    frame(&mut rail, 0.3, CTRL, Vec::new());
    // egui sizes a new area invisibly on its first frame; the next one places it.
    frame(&mut rail, 0.35, CTRL, Vec::new());
    // The popup paints after the rail, so its button is the last pin recorded.
    let button = rail
        .view
        .favorite_rects
        .iter()
        .rev()
        .find_map(|(tool, rect)| (*tool == members[1]).then_some(*rect))
        .expect("the held Ctrl painted the favorite");
    assert!(
        button.min.x > pointer.x && button.min.y > pointer.y,
        "beside the pointer"
    );
    let press = |pressed, modifiers| egui::Event::PointerButton {
        pos: button.center(),
        button: egui::PointerButton::Primary,
        pressed,
        modifiers,
    };
    frame(
        &mut rail,
        0.4,
        CTRL,
        vec![
            egui::Event::PointerMoved(button.center()),
            press(true, CTRL),
        ],
    );
    let none = egui::Modifiers::NONE;
    frame(&mut rail, 0.45, none, Vec::new());
    frame(&mut rail, 0.5, none, vec![press(false, none)]);
    assert_eq!(rail.tool(), Tool::Drawing(members[1]), "the click armed it");
    frame(&mut rail, 0.6, none, Vec::new());
    assert!(rail.view.popup_rect.is_none(), "the pick closed the popup");
    frame(&mut rail, 1.0, CTRL, vec![egui::Event::Copy]);
    frame(&mut rail, 1.5, CTRL, Vec::new());
    assert!(rail.view.popup_rect.is_none(), "Ctrl+C is a chord");
}

/// A lock or Fn key pressed, and repeated, under the held Ctrl is no chord:
/// the favorites stay up.
#[test]
fn a_lock_key_under_the_held_ctrl_keeps_the_favorites() {
    const CTRL: egui::Modifiers = egui::Modifiers {
        ctrl: true,
        command: true,
        ..egui::Modifiers::NONE
    };
    let ctx = egui::Context::default();
    let mut rail = ToolRail::new_rail();
    let mut drawings = Drawings::default();
    rail.toggle_favorite(first_family()[1]);
    let key = |key| egui::Event::Key {
        key,
        physical_key: Some(key),
        pressed: true,
        repeat: false,
        modifiers: CTRL,
    };
    let mut frame = |time: f64, extra: Option<egui::Key>| {
        let events = [egui::Event::ModifiersChanged(CTRL), key(egui::Key::ControlLeft)];
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 900.0))),
            time: Some(time),
            events: events
                .into_iter()
                .chain([egui::Event::PointerMoved(egui::pos2(500.0, 400.0))])
                .chain(extra.map(key))
                .collect(),
            ..Default::default()
        };
        let mut manager_open = false;
        let _ = ctx.test_pass(input, |ctx| rail.draw(ctx, &mut drawings, &mut manager_open));
        rail.view.popup_rect.is_some()
    };
    for time in [0.0, 0.3, 0.35] {
        frame(time, None);
    }
    assert!(frame(0.4, None), "the held Ctrl shows the favorites");
    for (step, lock) in [egui::Key::CapsLock, egui::Key::NumLock, egui::Key::Fn]
        .into_iter()
        .flat_map(|lock| [lock; 3])
        .enumerate()
    {
        assert!(frame(0.45 + 0.05 * step as f64, Some(lock)), "{lock:?} closed the favorites");
    }
}

/// A held key repeats its press; only the fresh one picks, so holding `P`
/// cannot flip the pencil on and off.
#[test]
fn holding_the_pencil_key_picks_it_once() {
    let ctx = egui::Context::default();
    let mut rail = ToolRail::new_rail();
    for repeat in [false, true, true] {
        let input = egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::P,
                physical_key: None,
                pressed: true,
                repeat,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        let _ = ctx.test_pass(input, |ctx| rail.handle_keys(ctx));
    }
    assert_eq!(rail.tool().id(), "brush");
}

#[test]
fn global_eye_and_lock_buttons_protect_every_drawing_without_deleting() {
    use quantick_drawings::ChartPoint;

    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
    let ctx = egui::Context::default();
    let mut rail = ToolRail::new_rail();
    let mut drawings = Drawings::default();
    // Registry-order-proof: place whatever the first tool needs rather
    // than assuming it is a one-click tool.
    let tool = DRAWING_TOOLS[0];
    for anchor in 0..tool.required_points() {
        drawings.place(tool, ChartPoint::at(anchor as f32, 100.0 + anchor as f64));
    }
    assert_eq!(drawings.items().len(), 1, "the object was placed");
    rail_frame_with(&mut rail, &mut drawings, &ctx, screen, Vec::new());

    let eye = rail.view.hide_all_rect.expect("hide-all rendered").center();
    click_at(&mut rail, &mut drawings, &ctx, screen, eye);
    assert!(drawings.all_hidden(), "hide-all engages the global layer");
    click_at(&mut rail, &mut drawings, &ctx, screen, eye);
    assert!(!drawings.all_hidden(), "hide-all toggles back off");

    let lock = rail.view.lock_all_rect.expect("lock-all rendered").center();
    click_at(&mut rail, &mut drawings, &ctx, screen, lock);
    assert!(drawings.all_locked(), "lock-all locks every drawing");
    click_at(&mut rail, &mut drawings, &ctx, screen, lock);
    assert!(!drawings.all_locked(), "lock-all toggles back to unlocked");
    assert_eq!(
        drawings.items().len(),
        1,
        "global protections must never delete"
    );
}
