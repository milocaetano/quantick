//! The form over the session's list, on an engine double whose lock text is the
//! JSON of its inputs.

use std::time::Instant;

use quantick_indicators::script_runtime::{Script, ScriptFault, ScriptLimits, ScriptRuntime};
use quantick_session::lock_watch::LockWatch;
use quantick_session::lock_watch::inputs::InputChange;
use quantick_stores::watched_locks::FILE;
use serde_json::json;

use super::*;
use crate::scratch::ScratchDir;

struct Engine;
struct Lock(serde_json::Value);

impl ScriptRuntime for Engine {
    fn load(&self, source: &str, _: ScriptLimits) -> Result<Box<dyn Script>, ScriptFault> {
        let text = source.lines().find(|line| line.starts_with('['));
        let inputs = text.and_then(|text| serde_json::from_str(text).ok());
        Ok(Box::new(Lock(inputs.ok_or(ScriptFault::OutOfMemory)?)))
    }
    fn detach(&self, job: Box<dyn FnOnce() + Send>) {
        job();
    }
}

impl Script for Lock {
    fn call(
        &mut self,
        _: &str,
        _: &serde_json::Value,
        _: u64,
    ) -> Result<serde_json::Value, ScriptFault> {
        Ok(json!({
            "declared": { "kind": "lock", "title": "Candle", "bars": [], "standing": false },
            "inputs": self.0,
        }))
    }
}

/// `most` and `on`.
fn text(default: &str) -> String {
    json!([
        {
            "type": "int", "key": "most", "title": "Most points", "default": default,
            "min": "0", "max": "100", "unit": "pts", "hint": "Each contract.",
            "looser": "up",
        },
        { "type": "bool", "key": "on", "title": "On", "default": true },
    ])
    .to_string()
}

/// `a.js` watched, with charts of two assets, and a lock without inputs.
fn watched(dir: &ScratchDir) -> WatchedLocks {
    let mut locks = WatchedLocks::new(LockWatch::new(&Engine, Instant::now), &Engine);
    locks.open(&dir.join(FILE));
    locks
        .watch("a.js", &text("5"), None, None, false)
        .expect("a lock");
    locks
        .watch("none.js", "[]", None, None, false)
        .expect("a lock");
    for asset in ["WIN", "BTC"] {
        locks.trades(asset);
    }
    locks
}

fn set(locks: &mut WatchedLocks, most: i64) {
    let change = InputChange {
        name: "most".to_owned(),
        value: Some(InputValue::Int(most)),
    };
    (locks.set_inputs("a.js", &[change], false)).expect("it takes it");
}

/// A frame of the window: every value goes back as it is shown.
fn paint(form: &mut LockInputsForm) {
    for at in 0..form.specs().len() {
        let value = shown(form, at);
        form.edit(at, value);
    }
}

/// The value shown at `at`.
fn shown(form: &LockInputsForm, at: usize) -> InputValue {
    form.values(at).expect("declared").0
}

fn sent(form: &LockInputsForm) -> serde_json::Value {
    form.call().input
}

#[test]
fn only_a_lock_with_inputs_has_a_row_and_a_form() {
    let dir = ScratchDir::new("lock-form-rows");
    let mut locks = watched(&dir);
    let row = |state| LockRow {
        id: "a.js".to_owned(),
        title: "Candle".to_owned(),
        state,
    };
    assert_eq!(rows(&locks), [row("watched only")]);
    let form = LockInputsForm::open(&locks, "a.js").expect("it has inputs");
    assert_eq!(form.title(), "Settings — Candle");
    assert_eq!(form.details(0), (Some("pts"), Some("Each contract.")));
    assert_eq!((form.details(1), form.note()), ((None, None), None));
    for none in ["none.js", "gone.js"] {
        assert!(LockInputsForm::open(&locks, none).is_none(), "{none}");
    }
    locks.count("a.js", true, false).expect("it counts");
    // No date is told yet, so what loosens it waits.
    set(&mut locks, 9);
    assert_eq!(rows(&locks), [row("changes tomorrow")]);
    let form = LockInputsForm::open(&locks, "a.js").expect("it has inputs");
    assert_eq!(form.note(), Some(WAITS_NOTE));
    set(&mut locks, 5);
    assert_eq!(rows(&locks), [row("counts on SIM")]);
}

#[test]
fn apply_sends_what_was_touched_of_its_row() {
    let dir = ScratchDir::new("lock-form-sent");
    let mut locks = watched(&dir);
    set(&mut locks, 7);
    let mut form = LockInputsForm::open(&locks, "a.js").expect("it has inputs");
    let int = InputValue::Int;
    assert_eq!(shown(&form, 0), int(7));
    form.edit(0, int(8));
    form.edit(0, int(7));
    assert!(!form.dirty(), "as it is kept");
    form.edit(1, InputValue::Bool(false));
    let off = json!({ "type": "bool", "value": false });
    let of = |row: &str, value: serde_json::Value| json!({ "row": row, "values": value });
    assert_eq!(sent(&form), of("a.js", json!({ "on": off })));
    form.answered(Some("no".to_owned()));
    paint(&mut form);
    assert!(form.dirty() && form.error.as_deref() == Some("no"));
    form.reset();
    paint(&mut form);
    assert_eq!((form.error.clone(), shown(&form, 0)), (None, int(5)));
    // `on` is at its default already, so nothing is sent for it.
    assert_eq!(sent(&form), of("a.js", json!({ "most": null })));
    form.answered(None);
    assert!(!form.dirty());
}

/// It would stay once a later text has another default.
#[test]
fn reset_takes_back_a_value_set_to_its_default_while_the_form_is_open() {
    let dir = ScratchDir::new("lock-form-default");
    let mut locks = watched(&dir);
    let mut form = LockInputsForm::open(&locks, "a.js").expect("it has inputs");
    form.reset();
    assert!(!form.dirty(), "nobody set it");
    set(&mut locks, 5);
    assert!(form.refresh(&locks));
    form.reset();
    assert_eq!(sent(&form)["values"], json!({ "most": null }));
    let back = InputChange {
        name: "most".to_owned(),
        value: None,
    };
    (locks.set_inputs("a.js", &[back], false)).expect("it takes it");
    form.answered(None);
    assert!(form.refresh(&locks));
    form.reset();
    assert!(!form.dirty(), "taken back already");
}

#[test]
fn an_open_form_follows_its_lock_and_keeps_the_draft_it_still_takes() {
    let dir = ScratchDir::new("lock-form-follows");
    let mut locks = watched(&dir);
    let mut form = LockInputsForm::open(&locks, "a.js").expect("it has inputs");
    form.edit(1, InputValue::Bool(false));
    set(&mut locks, 9);
    assert!(form.refresh(&locks));
    assert_eq!(shown(&form, 0), InputValue::Int(9));
    assert!(form.dirty());
    // Another text, whose `on` is no switch.
    let other = json!([{ "type": "int", "key": "on", "title": "On", "default": "1" }]);
    (locks.watch("a.js", &other.to_string(), None, None, false)).expect("a lock");
    assert!(form.refresh(&locks));
    assert_eq!((form.dirty(), shown(&form, 0)), (false, InputValue::Int(1)));
    locks.stop("a.js", false).expect("saves");
    assert!(!form.refresh(&locks));
}

#[test]
fn a_form_holding_edits_stays_when_another_lock_is_asked_for() {
    let dir = ScratchDir::new("lock-form-open-over");
    let mut locks = watched(&dir);
    locks
        .watch("b.js", &text("7"), None, None, false)
        .expect("a lock");
    let mut open = None;
    // What is asked for, then whether it opened and which lock is shown.
    for (asked, opened, on) in [("a.js", true, "a.js"), ("b.js", true, "b.js")] {
        assert_eq!(LockInputsForm::open_over(&mut open, &locks, asked), opened);
        assert_eq!(open.as_ref().map(LockInputsForm::id), Some(on));
    }
    open.as_mut().expect("open").edit(0, InputValue::Int(9));
    let held = open.clone().expect("open");
    for (asked, says) in [("b.js", false), ("none.js", false), ("a.js", true)] {
        assert!(
            !LockInputsForm::open_over(&mut open, &locks, asked),
            "{asked}"
        );
        let form = open.as_ref().expect("still open");
        assert_eq!((form.id(), form.dirty()), ("b.js", true), "{asked}");
        assert_eq!(form.call(), held.call(), "{asked}");
        assert_eq!(form.error.as_deref(), says.then_some(EDITS_HELD), "{asked}");
    }
    open.as_mut().expect("open").answered(None);
    assert!(LockInputsForm::open_over(&mut open, &locks, "a.js"));
    assert_eq!(open.as_ref().map(LockInputsForm::id), Some("a.js"));
}
