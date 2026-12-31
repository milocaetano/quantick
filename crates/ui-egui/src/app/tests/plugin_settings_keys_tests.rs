//! What is typed into a plugin's settings form stays in the form: no order
//! key, no type-ahead, and no agent takes the form away from under it.

use std::cell::RefCell;
use std::rc::Rc;

use egui_kittest::kittest::Queryable as _;
use quantick_shell_runtime::plugin_panel::PanelHand as _;
use quantick_ui_model::plugin_settings_form::{Draft, SettingsForm};
use serde_json::json;

use super::*;
use crate::dock::DockTab;

const PLUGIN: &str = "form-keys";

/// The form's plugin: a required user, a required saved secret and a destination.
fn form() -> SettingsForm {
    let row = |key: &str, kind: &str, destination: bool| {
        json!({ "key": key, "label": key, "kind": kind, "required": key != "host",
            "advanced": false, "secret_destination": destination,
            "secret_set": (kind == "secret").then_some(true),
            "source": if kind == "secret" { "saved" } else { "unset" } })
    };
    let read = json!({ "plugin": PLUGIN, "by_hand_only": true, "sends_orders": false,
        "settings": [row("user", "text", false), row("key", "secret", false),
            row("host", "text", true)] });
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
        let form = app.plugin_panel().hold_form(form());
        let mut open = Self {
            h: app_harness(app, TEST_WINDOW),
            form,
        };
        open.until("password");
        open
    }

    /// Frames until the field named `label` is painted.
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

    /// Every trading command the journal holds.
    fn orders(&self) -> usize {
        let journal = self
            .h
            .state()
            .control
            .control_access
            .as_ref()
            .unwrap()
            .journal();
        let events = journal.read(1, 256, 1 << 20).events;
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
        use egui::Key;
        let before = self.orders();
        let (none, shift) = (egui::Modifiers::NONE, egui::Modifiers::SHIFT);
        for (key, modifiers, text) in [
            (Key::B, shift, Some("B")),
            (Key::ArrowLeft, none, None),
            (Key::S, shift, Some("S")),
            (Key::ArrowUp, none, None),
            (Key::Num1, none, Some("1")),
            (Key::ArrowRight, none, None),
            (Key::Num5, none, Some("5")),
            (Key::ArrowDown, none, None),
            (Key::B, shift, Some("B")),
        ] {
            self.key(key, modifiers, text);
        }
        assert_eq!(self.orders(), before, "{when}: no order call");
        let switch = &self.h.state().surfaces.bar_switch.model_state;
        assert!(switch.open().is_none(), "{when}: no type-ahead");
        let form = self.form.borrow();
        let typed = form.fields.iter().find_map(|field| match &field.draft {
            Draft::Secret { typed, .. } => Some(typed.chars()),
            _ => None,
        });
        assert_eq!(typed, Some(5), "{when}: all of it in the field");
    }
}

#[test]
fn a_password_stays_in_the_field_it_was_typed_into() {
    let mut open = Open::new();
    open.click_field();
    open.types_a_password("clicked");

    // A destination edited and put back: what was typed stays in sight.
    for (host, asked) in [("x", true), ("", false)] {
        for field in &mut open.form.borrow_mut().fields {
            if let (true, Draft::Text { now, .. }) = (field.view.key == "host", &mut field.draft) {
                host.clone_into(now);
            }
        }
        open.h.run_steps(2);
        assert_eq!(open.form.borrow().moved(), asked);
        assert!(open.h.query_by_label_contains("password").is_some());
    }

    // Clear empties the field and keeps the keyboard in it.
    open.h.get_by_label("Clear").click();
    open.h.run_steps(3);
    open.types_a_password("after Clear");

    // Refused at the window: the user name is missing.
    open.h.get_by_label("Save").click();
    open.h.run_steps(3);
    open.click_field();
    open.key(egui::Key::A, egui::Modifiers::COMMAND, None);
    open.types_a_password("after a refused Save");
}

#[test]
fn an_agent_neither_opens_nor_closes_over_unsaved_edits() {
    let mut open = Open::new();
    open.click_field();
    open.key(egui::Key::Num7, egui::Modifiers::NONE, Some("7777"));
    grant_annotate_for_test(open.h.state_mut(), "all-reads,cockpit,cockpit.layout");
    let directory = gateway_on(&mut open.h, "plugin-settings-agent");
    let mut client = quantick_control_local::client::LocalClient::connect(
        &directory,
        None,
        cockpit_test_options(),
    )
    .expect("the agent connects");
    for (at, (call, input)) in [
        ("plugin.settings.form", json!({ "close": true })),
        ("plugin.settings.form", json!({ "plugin": "another" })),
        ("dock.toggle", json!({})),
        ("dock.tab.open", json!({ "panel": "session" })),
    ]
    .into_iter()
    .enumerate()
    {
        // A key on each: some of these calls ask for one.
        let name = format!("edits-{at}");
        let key = quantick_control::id::IdempotencyKey::new(name.clone()).expect("key");
        let id = quantick_control::id::RequestId::new(name).expect("id");
        let sent = client
            .send_with_request_id(id, call, 1, input.clone(), Some(key))
            .expect("the request is sent");
        for _ in 0..400 {
            open.h.step();
            if client.reply_pending(std::time::Duration::from_millis(5)) {
                break;
            }
        }
        let answer = client.read().expect("the gateway answered");
        assert_eq!(answer.request_id, sent);
        let refused = format!("{:?}", answer.outcome);
        assert!(
            refused.contains("unsaved edits"),
            "{call} {input}: {refused}"
        );
    }
    open.h.run_steps(3);
    assert!(
        open.h.state_mut().plugin_panel().form_edited(),
        "the form stands"
    );
}
