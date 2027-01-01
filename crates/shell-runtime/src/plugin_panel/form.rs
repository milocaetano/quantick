//! The open settings form between frames: read and saved through the
//! `plugin.settings.*` calls as the trader's hand, and dropped, its typed
//! secrets wiped with it, once it is closed or the drawer is left.

use std::cell::RefCell;
use std::rc::Rc;

use quantick_control::error::{ControlError, codes};
use quantick_control_handlers::plugin_list::settings::{
    PluginSettings, PluginSettingsChanged, READ_CAPABILITY_ID, SET_CAPABILITY_ID,
};
use quantick_control_wire::command::Invoke;
use quantick_ui_model::plugin_panel as model;
use quantick_ui_model::plugin_settings_form::{Ask, SettingsForm};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::PanelHand;

/// `id` as the trader's hand with `input`.
fn call<H: PanelHand + ?Sized>(
    host: &mut H,
    id: &'static str,
    input: Value,
) -> Result<Value, ControlError> {
    let call = Invoke {
        id,
        version: 1,
        input,
    };
    host.invoke(call)
}

/// `answer` as the shape its call declares.
fn decoded<T: DeserializeOwned>(answer: Value) -> Result<T, ControlError> {
    serde_json::from_value(answer)
        .map_err(|why| ControlError::known(codes::CAPABILITY_UNAVAILABLE, why.to_string(), false))
}

fn read<H: PanelHand + ?Sized>(host: &mut H, plugin: &str) -> Result<PluginSettings, ControlError> {
    decoded(call(host, READ_CAPABILITY_ID, json!({ "plugin": plugin }))?)
}

fn save<H: PanelHand + ?Sized>(host: &mut H, form: &Rc<RefCell<SettingsForm>>) {
    let Some(input) = form.borrow_mut().save_input() else {
        return;
    };
    let answer = call(host, SET_CAPABILITY_ID, input).and_then(decoded::<PluginSettingsChanged>);
    match answer {
        Ok(done) => form.borrow_mut().saved(&done),
        Err(why) => {
            if !form.borrow_mut().refused(&why) {
                return;
            }
        }
    }
    let plugin = form.borrow().plugin.clone();
    match read(host, &plugin) {
        Ok(read) => form.borrow_mut().read_again(read),
        // Closed rather than left holding what was typed.
        Err(why) => {
            let panel = host.plugin_panel();
            (panel.slot.open, panel.form) = (None, None);
            panel.refused = Some(why.message);
        }
    }
}

impl super::PluginPanel {
    /// Whether the open form has edits Save would send: an agent then takes
    /// it from the user by no call.
    pub fn form_edited(&self) -> bool {
        let form = self.form.as_ref();
        form.is_some_and(|form| form.borrow().edited())
    }
}

#[cfg(any(feature = "harness", test))]
impl super::PluginPanel {
    /// A form of a required user, a required saved secret and a destination, as
    /// if read and opened: for a window test with no plugin installed.
    ///
    /// # Errors
    /// The read it builds does not have the shape a form is made from.
    pub fn hold_keys_form(&mut self) -> Result<Rc<RefCell<SettingsForm>>, ControlError> {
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
        let form = SettingsForm::new("Keys".to_owned(), decoded(read)?);
        self.slot.open = Some(form.plugin.clone());
        let form = Rc::new(RefCell::new(form));
        self.form = Some(Rc::clone(&form));
        Ok(form)
    }
}

/// Carry out what the painted form asked, then have the open form be the one
/// wanted; the drawer not `open` on the panel wants none.
pub(super) fn settle<H: PanelHand + ?Sized>(host: &mut H, open: bool) {
    let form = host.plugin_panel().form.clone();
    let ask = form.as_ref().and_then(|form| form.borrow_mut().ask.take());
    match (form, ask) {
        (Some(_), Some(Ask::Cancel)) => host.plugin_panel().slot.open = None,
        (Some(form), Some(Ask::Save)) => save(host, &form),
        _ => {}
    }
    let panel = host.plugin_panel();
    if !open && !panel.slot.raise {
        panel.slot.open = None;
    }
    let wanted = panel.slot.open.clone();
    let have = panel.form.as_ref().map(|form| form.borrow().plugin.clone());
    if wanted == have {
        return;
    }
    if let Some(left) = panel.form.take()
        && let Some(said) = left.borrow().closing()
    {
        panel.refused = Some(said.to_owned());
    }
    let Some(plugin) = wanted else {
        return;
    };
    match read(host, &plugin) {
        Ok(read) => {
            let panel = host.plugin_panel();
            let found = panel.shelf.found.as_ref();
            let found = found.and_then(|found| found.plugins.get(&plugin));
            let name = found.map_or_else(|| plugin.clone(), |found| found.manifest.name.clone());
            panel.select(Some(model::MANAGER.to_owned()));
            panel.form = Some(Rc::new(RefCell::new(SettingsForm::new(name, read))));
        }
        Err(why) => {
            let panel = host.plugin_panel();
            panel.slot.open = None;
            panel.refused = Some(why.message);
        }
    }
}
