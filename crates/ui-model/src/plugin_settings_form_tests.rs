use super::*;

const CANARY: &str = "canary-secret";

fn form() -> SettingsForm {
    let row = |key: &str, kind: &str, extra: Value| {
        let mut row = json!({ "key": key, "label": key, "kind": kind, "required": false,
            "advanced": false, "secret_destination": false });
        for (name, value) in extra.as_object().unwrap() {
            row[name] = value.clone();
        }
        row
    };
    let read = json!({ "plugin": "probe", "by_hand_only": true, "sends_orders": false,
    "settings": [
        row("port", "number", json!({ "min": 1, "max": 9, "source": "saved", "value": 3 })),
        row("at", "time", json!({ "source": "unset" })),
        row("hosts", "list", json!({ "secret_destination": true, "source": "saved",
            "value": ["a"] })),
        row("key", "secret", json!({ "required": true, "secret_set": true,
            "source": "saved" })),
    ]});
    SettingsForm::new("Probe".to_owned(), serde_json::from_value(read).unwrap())
}

fn field<'a>(form: &'a mut SettingsForm, key: &str) -> &'a mut Field {
    let found = form.fields.iter_mut().find(|field| field.view.key == key);
    found.unwrap()
}

fn write(form: &mut SettingsForm, key: &str, text: &str) {
    match &mut field(form, key).draft {
        Draft::Text { now, .. } => text.clone_into(now),
        Draft::Secret { typed, .. } => typed.absorb(&mut text.to_owned()),
        _ => panic!("{key} takes no text"),
    }
}

#[test]
fn save_sends_only_what_was_edited_and_required_come_first() {
    let mut form = form();
    assert_eq!(form.fields[0].view.key, "key");
    let untouched = form.save_input().unwrap();
    assert_eq!(
        untouched,
        json!({ "plugin": "probe", "set": {}, "secrets": {}, "clear": [], "clear_secrets": [] })
    );
    write(&mut form, "port", " ");
    write(&mut form, "at", "09:30");
    write(&mut form, "key", CANARY);
    assert_eq!(
        form.save_input().unwrap(),
        json!({ "plugin": "probe", "set": { "at": "09:30" }, "secrets": { "key": CANARY },
            "clear": ["port"], "clear_secrets": [] })
    );
}

#[test]
fn what_the_form_can_tell_is_said_at_the_field_and_nothing_is_built() {
    let long = "x".repeat(MAX_SECRET_BYTES + 1);
    for (key, text) in [
        ("port", "ten"),
        ("port", "10"),
        ("port", "0"),
        ("at", "24:00"),
        ("key", "abc"),
        ("key", "ab\tcd"),
        ("key", long.as_str()),
        // A new destination: the required secret is asked again.
        ("hosts", "b"),
    ] {
        let mut form = form();
        write(&mut form, key, text);
        assert!(form.save_input().is_none(), "{key} {text:.20}");
        let at = if key == "hosts" { "key" } else { key };
        assert!(field(&mut form, at).error.is_some(), "{key} {text:.20}");
    }
}

#[test]
fn a_secret_is_wiped_at_its_source_and_replaced_whole_after_select_all() {
    let mut secret = SecretText::default();
    let room = secret.text.capacity();
    let mut typed = format!("{CANARY}\r\n");
    secret.absorb(&mut typed);
    assert!(typed.is_empty());
    assert_eq!(secret.chars(), CANARY.len());
    secret.select_all();
    secret.absorb(&mut "next".to_owned());
    secret.backspace();
    assert_eq!(secret.text.as_str(), "nex");
    secret.absorb(&mut "x".repeat(MAX_SECRET_BYTES));
    assert_eq!(secret.chars(), 3, "too long is refused whole");
    assert_eq!(secret.text.capacity(), room, "the buffer never moves");
}

/// A refusal as the call answers it, `code` in its details.
fn refusal(code: &str, why: &str) -> ControlError {
    let mut error = ControlError::known(codes::CAPABILITY_UNAVAILABLE, why, true);
    error.context.details = Some(json!({ "code": code }));
    error
}

#[test]
fn a_save_that_wrote_nothing_keeps_the_edits_and_a_partly_saved_one_reads_again() {
    let mut form = form();
    write(&mut form, "at", "09:30");
    let why = "setting 'at' does not take this value";
    assert!(!form.refused(&ControlError::invalid_request(why)));
    assert_eq!(field(&mut form, "at").error.as_deref(), Some(why));
    let not = refusal("plugin_settings_not_saved", "the store refused");
    assert!(!form.refused(&not), "nothing written: not read again");
    assert_eq!(form.said.as_deref(), Some("the store refused"));
    assert!(form.edited());
    let partly = refusal(
        "plugin_settings_partly_saved",
        "partly saved: the store refused",
    );
    assert!(form.refused(&partly));
    assert_eq!(
        form.said.as_deref(),
        Some("partly saved: the store refused")
    );
}

#[test]
fn a_switch_says_its_default_as_on_or_off() {
    let read = json!({ "plugin": "probe", "by_hand_only": false, "sends_orders": false,
        "settings": [{ "key": "depth", "label": "depth", "kind": "switch", "required": false,
            "advanced": false, "secret_destination": false, "default": true }]});
    let form = SettingsForm::new("Probe".to_owned(), serde_json::from_value(read).unwrap());
    assert_eq!(form.fields[0].hint().as_deref(), Some("default: on"));
    assert_eq!(form.on_save(), "This plugin's open charts reconnect.");
}

#[test]
fn closing_says_nothing_was_saved_only_after_an_edit() {
    let mut form = form();
    assert_eq!(form.closing(), None);
    write(&mut form, "at", "10:00");
    assert_eq!(form.closing(), Some(NOTHING_SAVED));
}

#[test]
fn a_required_secret_can_be_cleared() {
    let mut form = form();
    let Draft::Secret { remove, .. } = &mut field(&mut form, "key").draft else {
        panic!("key is a secret");
    };
    *remove = true;
    assert_eq!(form.save_input().unwrap()["clear_secrets"], json!(["key"]));
}
