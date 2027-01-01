//! What is typed into a plugin's settings form stays in the form: no order
//! key, no type-ahead, and no agent takes the form away from under it.

use std::cell::RefCell;
use std::rc::Rc;

use egui_kittest::kittest::Queryable as _;
use quantick_control::id::{IdempotencyKey, RequestId};
use quantick_control_local::client::discover_in;
use quantick_ui_model::plugin_settings_form::{Draft, SettingsForm};
use serde_json::json;

use super::*;
use crate::dock::DockTab;

// A required user, a required saved secret and a destination.
fn form() -> SettingsForm {
    let settings: Vec<_> = [("user", "text"), ("key", "secret"), ("host", "text")]
        .map(|(key, kind)| {
            json!({ "key": key, "label": key, "kind": kind, "required": key != "host",
                "advanced": false, "secret_destination": key == "host",
                "secret_set": (kind == "secret").then_some(true),
                "source": if kind == "secret" { "saved" } else { "unset" } })
        })
        .into();
    let read = json!({ "plugin": "form-keys", "by_hand_only": true, "sends_orders": false,
        "settings": settings });
    SettingsForm::new("Keys".to_owned(), serde_json::from_value(read).unwrap())
}

struct Open {
    h: AppHarness,
    form: Rc<RefCell<SettingsForm>>,
}

impl Open {
    fn new() -> Self {
        let (mut app, _commands) = app_with_history(40);
        app.surfaces.dock.open_tab(DockTab::Plugins);
        let form = app.runtime.plugin_panel.hold_form(form());
        let h = app_harness(app, TEST_WINDOW);
        let mut open = Self { h, form };
        open.until("password");
        open
    }

    fn until(&mut self, label: &str) {
        for _ in 0..600 {
            self.h.step();
            if self.h.query_by_label_contains(label).is_some() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("no {label} is painted");
    }

    fn orders(&self) -> usize {
        let access = self.h.state().control.control_access.as_ref();
        let events = access.unwrap().journal().read(1, 256, 1 << 20).events;
        let kinds = events.iter().map(|event| event.kind.as_str());
        kinds.filter(|kind| kind.starts_with("trade.")).count()
    }

    fn click_field(&mut self) {
        self.h.get_by_label_contains("password").click();
        self.h.run_steps(3);
    }

    fn key(&mut self, key: egui::Key, modifiers: egui::Modifiers, text: Option<&str>) {
        self.h.key_press_modifiers(modifiers, key);
        if let Some(text) = text {
            self.h.event(egui::Event::Text(text.to_owned()));
        }
        self.h.run_steps(2);
    }

    /// A password of order keys, digits and arrows; all of it must be typed.
    fn types_a_password(&mut self, when: &str) {
        use egui::Key::{ArrowDown, ArrowLeft, ArrowRight, ArrowUp, B, Num1, Num5, S};
        let before = self.orders();
        for key in [
            B, ArrowLeft, S, ArrowUp, Num1, ArrowRight, Num5, ArrowDown, B,
        ] {
            let text = [(B, "B"), (S, "S"), (Num1, "1"), (Num5, "5")];
            let text = text
                .iter()
                .find(|(typed, _)| *typed == key)
                .map(|pair| pair.1);
            let shift = matches!(key, B | S);
            let held = [egui::Modifiers::NONE, egui::Modifiers::SHIFT][usize::from(shift)];
            self.key(key, held, text);
        }
        assert_eq!(self.orders(), before, "{when}: no order call");
        let switch = &self.h.state().surfaces.bar_switch.model_state;
        assert!(switch.open().is_none(), "{when}: no type-ahead");
        assert_eq!(self.typed(), Some(5), "{when}: all of it in the field");
    }

    fn typed(&self) -> Option<usize> {
        let form = self.form.borrow();
        form.fields.iter().find_map(|field| match &field.draft {
            Draft::Secret { typed, .. } => Some(typed.chars()),
            _ => None,
        })
    }
}

#[test]
fn a_password_stays_in_the_field_it_was_typed_into() {
    let mut open = Open::new();
    open.click_field();
    open.types_a_password("clicked");

    // A destination edited and put back: what was typed stays in sight.
    for (host, asked) in [("x", true), ("", false)] {
        if let Draft::Text { now, .. } = &mut open.form.borrow_mut().fields[2].draft {
            host.clone_into(now);
        }
        open.h.run_steps(2);
        assert_eq!(open.form.borrow().moved(), asked);
        assert!(open.h.query_by_label_contains("password").is_some());
    }

    // Clear keeps the keyboard in the field.
    open.h.get_by_label("Clear").click();
    open.h.run_steps(3);
    open.types_a_password("after Clear");

    // Refused at the window: the user name is missing.
    open.h.get_by_label("Save").click();
    open.h.run_steps(3);
    open.click_field();
    open.key(egui::Key::A, egui::Modifiers::COMMAND, None);
    open.types_a_password("after a refused Save");

    // A press on the chart takes the keyboard at once: no letter follows it in.
    open.h.drag_at(egui::pos2(400.0, 450.0));
    open.h.step();
    assert!(
        !open.h.ctx.egui_wants_keyboard_input(),
        "pressed on the chart"
    );
    open.h.event(egui::Event::Text("q".to_owned()));
    open.h.run_steps(2);
    assert_eq!(open.typed(), Some(5), "typed after the press");
}

#[test]
fn an_agent_neither_opens_nor_closes_over_unsaved_edits() {
    let mut open = Open::new();
    open.click_field();
    open.key(egui::Key::Num7, egui::Modifiers::NONE, Some("7777"));
    grant_annotate_for_test(open.h.state_mut(), "all-reads,cockpit,cockpit.layout");
    let directory = gateway_on(&mut open.h, "plugin-settings-agent");
    let found = discover_in(&directory, &cockpit_test_options()).expect("discovery");
    let mut client = found.select(None).expect("the agent connects");
    for (at, (call, input)) in [
        ("plugin.settings.form", json!({ "close": true })),
        ("plugin.settings.form", json!({ "plugin": "another" })),
        ("dock.toggle", json!({})),
        ("dock.tab.open", json!({ "panel": "session" })),
    ]
    .into_iter()
    .enumerate()
    {
        let id = RequestId::new(format!("edits-{at}")).expect("id");
        let key = IdempotencyKey::new(format!("edits-{at}")).ok();
        let sent = client.send_with_request_id(id, call, 1, input.clone(), key);
        let sent = sent.expect("the request is sent");
        for _ in 0..400 {
            open.h.step();
            if client.reply_pending(std::time::Duration::from_millis(5)) {
                break;
            }
        }
        let answer = client.read().expect("the gateway answered");
        assert_eq!(answer.request_id, sent);
        let said = format!("{:?}", answer.outcome);
        assert!(said.contains("unsaved edits"), "{call} {input}: {said}");
    }
    open.h.run_steps(3);
    let panel = &open.h.state().runtime.plugin_panel;
    assert!(panel.form_edited(), "the form stands");
}
