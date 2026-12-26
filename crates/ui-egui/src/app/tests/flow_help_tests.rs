//! The band's `?` and the popup under it, on the real window.
use super::*;
use quantick_control_handlers::home_tab;

const HELP: HeaderControl = HeaderControl::Settings(PanelControl::Help);

fn key(h: &AppHarness, control: HeaderControl) -> egui::Rect {
    let painted = &h.state().active_tab().flow_pane.frame.header_controls;
    painted.iter().find(|(seen, _)| *seen == control).unwrap().1
}

/// Whether the popup is on screen, down to its last row: it does not scroll
/// where the window has the room.
fn told(h: &mut AppHarness) -> bool {
    h.run_steps(3);
    h.output().shapes.iter().any(|shape| {
        matches!(&shape.shape, egui::Shape::Text(text)
            if text.galley.job.text == "Buys and sells together"
                && shape.clip_rect.contains_rect(shape.shape.visual_bounding_rect()))
    })
}

/// The canvas carries no legend; the `?` left of the gear opens it, and it
/// closes on the key again, on Esc and on a press outside, while the chart
/// under it keeps its place.
#[test]
fn the_help_key_opens_the_popup_and_every_way_out_closes_it() {
    let (mut h, _ends) = flow_harness();
    assert!(!told(&mut h));
    let help = key(&h, HELP);
    assert!(help.right() < key(&h, GEAR).left());
    let chart = |h: &AppHarness| h.state().active_tab().flow_pane.frame.chart_area;
    let before = chart(&h);
    let below = before.expect("a painted chart").egui().left_bottom() + egui::vec2(20.0, -20.0);
    let escape = |pressed| {
        vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]
    };
    let click = |at| [press_at(at, true), press_at(at, false)];
    let ways = [
        ("the key", click(help.center())),
        ("Esc", [escape(true), escape(false)]),
        ("outside", click(below)),
    ];
    for (name, leave) in ways {
        click_at(&mut h, help.center());
        assert!(told(&mut h), "{name}: open");
        assert_eq!(chart(&h), before, "{name}: the chart keeps its place");
        step_with(&mut h, leave);
        assert!(!told(&mut h), "{name}: closed");
        h.run_steps(60);
    }
}

/// Hiding the flow pane, by the layout or by Home, closes the popup: it does
/// not wait to return with the pane.
#[test]
fn hiding_the_flow_pane_closes_the_popup() {
    let (mut h, _ends) = flow_harness();
    let open = |h: &AppHarness| {
        let flow = h.state().active_tab().flow_pane.orderflow.as_ref();
        flow.unwrap().settings_panel.help_open()
    };
    for home in [false, true] {
        let help = key(&h, HELP);
        click_at(&mut h, help.center());
        assert!(told(&mut h) && open(&h), "home {home}: open");
        if home {
            home_tab::show_home(h.state_mut().as_window()).unwrap();
        } else {
            h.state_mut()
                .active_tab_mut()
                .set_layout(CanvasLayout::Time);
        }
        assert!(!told(&mut h), "home {home}: gone with its pane");
        assert!(!open(&h), "home {home}: reads closed");
        if home {
            home_tab::leave_home(h.state_mut().as_window()).unwrap();
        } else {
            (h.state_mut().active_tab_mut()).set_layout(CanvasLayout::TimeAndFlow);
        }
        assert!(!told(&mut h), "home {home}: stays closed");
        h.run_steps(60);
    }
}
