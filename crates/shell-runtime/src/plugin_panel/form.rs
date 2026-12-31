//! The open settings form between frames: read and saved through the
//! `plugin.settings.*` calls as the trader's hand, and dropped, its typed
//! secrets wiped with it, once it is closed or the drawer is left.

use std::cell::RefCell;
use std::rc::Rc;

use quantick_control::error::codes;
use quantick_control_handlers::plugin_list::settings::{
    PluginSettings, PluginSettingsChanged, READ_CAPABILITY_ID, SET_CAPABILITY_ID,
};
use quantick_control_wire::command::Invoke;
use quantick_ui_model::plugin_panel as model;
use quantick_ui_model::plugin_settings_form::{Ask, SettingsForm};
use serde_json::{Value, json};

use super::PanelHand;

/// `id` as the trader's hand with `input`; of a refusal, whether nothing was
/// written and why.
fn call<H: PanelHand + ?Sized>(
    host: &mut H,
    id: &'static str,
    input: Value,
) -> Result<Value, (bool, String)> {
    let call = Invoke {
        id,
        version: 1,
        input,
    };
    host.invoke(call).map_err(|refused| {
        let nothing_written = refused.code.as_str() == codes::INVALID_REQUEST;
        (nothing_written, refused.message)
    })
}

fn read<H: PanelHand + ?Sized>(host: &mut H, plugin: &str) -> Result<PluginSettings, String> {
    let input = json!({ "plugin": plugin });
    let answer = call(host, READ_CAPABILITY_ID, input).map_err(|(_, why)| why)?;
    serde_json::from_value(answer).map_err(|why| why.to_string())
}

fn save<H: PanelHand + ?Sized>(host: &mut H, form: &Rc<RefCell<SettingsForm>>) {
    let Some(input) = form.borrow_mut().save_input() else {
        return;
    };
    let answer = call(host, SET_CAPABILITY_ID, input).and_then(|answer| {
        let done = serde_json::from_value::<PluginSettingsChanged>(answer);
        done.map_err(|why| (false, why.to_string()))
    });
    let reenter = match answer {
        Ok(done) => {
            form.borrow_mut().saved(&done);
            done.reenter_secrets
        }
        Err((nothing_written, why)) => {
            if !form.borrow_mut().refused(nothing_written, &why) {
                return;
            }
            Vec::new()
        }
    };
    let plugin = form.borrow().plugin.clone();
    match read(host, &plugin) {
        Ok(read) => form.borrow_mut().read_again(read, &reenter),
        // Closed rather than left holding what was typed.
        Err(why) => {
            let panel = host.plugin_panel();
            (panel.slot.open, panel.form) = (None, None);
            panel.refused = Some(why);
        }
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
            panel.refused = Some(why);
        }
    }
}
