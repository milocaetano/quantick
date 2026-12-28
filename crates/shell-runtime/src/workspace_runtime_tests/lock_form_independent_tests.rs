//! Throwaway: the lock input form over watched locks on the real script engine.

use quantick_indicators::{InputValue, Rgba8};
use quantick_ui_model::lock_inputs_form::{LockInputsForm, rows};
use serde_json::{Value, json};

use super::lock_calls_tests::Host;
use super::*;
use crate::hand_calls::settle_lock_inputs as settle;
use crate::lock_inputs::shown;

const S: &str = "t.js";

fn write(home: &ScratchDir, text: &str) {
    home.write("library/t.js", text);
}

/// The lock watched by the trader, three prints in, its form open.
fn opened(home: &ScratchDir, text: &str) -> Host {
    write(home, text);
    let mut host = Host::open(home);
    host.human = true;
    host.prints(1, 3);
    host.invoke("trade.lock.script.watch", &json!({ "script": S }))
        .expect("a lock");
    open(&mut host);
    host
}

fn open(host: &mut Host) {
    let form = LockInputsForm::open(&host.desk.runtime.watched_locks, S);
    host.desk.runtime.lock_inputs = Some(form.expect("it has inputs"));
}

fn at(form: &LockInputsForm, name: &str) -> usize {
    let specs = form.specs().iter();
    specs.clone().position(|s| s.name() == name).expect(name)
}

/// One frame of the window: paint, `act`, and Apply or not.
fn frame(host: &mut Host, apply: bool, act: impl FnOnce(&mut LockInputsForm)) {
    let mut form = shown(host).expect("open");
    for at in 0..form.specs().len() {
        let value = form.values(at).expect("a value").0;
        form.edit(at, value);
    }
    act(&mut form);
    settle(host, form, true, apply);
}

fn read(host: &mut Host) -> LockInputsForm {
    host.desk.runtime.lock_inputs.clone().expect("open")
}

fn value(host: &mut Host, name: &str) -> InputValue {
    let form = read(host);
    form.values(at(&form, name)).expect("a value").0
}

fn kept(host: &Host) -> Vec<InputValue> {
    let locks = host.desk.runtime.watched_locks.watch.locks();
    locks[0].inputs.common.clone()
}

fn in_force(host: &Host) -> quantick_session::lock_watch::inputs::LockInputs {
    let locks = host.desk.runtime.watched_locks.counting().in_force();
    locks[0].loaded.as_ref().expect("loads").1.clone()
}

const ALL: &str = r##"lock("All", {}, (ask) => ({ warn: `${n}|${x}|${on}|${word}|${ink}|${from}` }));
const n = input.int("Points", 5, { key: "n", min: 0, max: 100, unit: "pts", hint: "h", looser: "up" });
const x = input.float("Ratio", 0.3, { key: "x", min: 0, max: 1, step: 0.1 });
const on = input.bool("On", true, { key: "on", looser: "down" });
const word = input.string("Word", "abc", { key: "word" });
const ink = input.color("Ink", "#11223344", { key: "ink" });
const from = input.time("From", "09:30", { key: "from", looser: "down" });"##;

#[test]
fn every_kind_goes_through_apply_reset_and_a_restart_to_the_script() {
    let _healthy = super::lock_count_tests::healthy();
    let home = ScratchDir::new("independent-kinds");
    let mut host = opened(&home, ALL);
    let defaults = kept(&host);
    let wanted = [
        InputValue::Int(7),
        InputValue::Float(0.6),
        InputValue::Bool(false),
        InputValue::Str("a \"q\" z".to_owned()),
        InputValue::Color(Rgba8::new(1, 2, 3, 4)),
        InputValue::Str("18:05".to_owned()),
    ];
    frame(&mut host, true, |form| {
        for (at, value) in wanted.iter().enumerate() {
            form.edit(at, value.clone());
        }
    });
    assert_eq!(read(&mut host).error, None);
    assert_eq!(kept(&host), wanted, "a watched lock takes it at once");
    host.prints(4, 1);
    host.buy();
    host.prints(5, 1);
    let answer = host.answers(0, 1).remove(0);
    let reason = answer["answer"].to_string();
    assert!(reason.contains("7|0.6|false|a "), "{reason}");
    assert!(reason.contains("#01020304|18:05"), "{reason}");
    host.restart(&home);
    open(&mut host);
    assert_eq!(kept(&host), wanted, "after a restart");
    frame(&mut host, false, LockInputsForm::reset);
    assert_eq!(kept(&host), wanted, "nothing before Apply");
    frame(&mut host, true, |_| {});
    assert_eq!(kept(&host), defaults);
    assert!(!read(&mut host).dirty());
}

const PER_ASSET: &str = r#"lock("Own", {}, (ask) => ({ warn: `most ${most} and ${all}` }));
const most = input.int("Most", 5, { key: "most", perAsset: true, looser: "up", min: 0 });
const all = input.int("All", 1, { key: "all" });"#;

#[test]
fn two_assets_keep_their_own_values_and_the_order_goes_by_its_assets() {
    let _healthy = super::lock_count_tests::healthy();
    let home = ScratchDir::new("independent-assets");
    let mut host = opened(&home, PER_ASSET);
    host.desk.runtime.watched_locks.trades("OTHER");
    let mine = host.account().lock_at().asset.to_owned();
    frame(&mut host, false, |_| {});
    assert_eq!(read(&mut host).assets().len(), 2, "{mine}");
    for (asset, most) in [
        (Some(mine.clone()), 3),
        (Some("OTHER".to_owned()), 9),
        (None, 7),
    ] {
        frame(&mut host, false, |form| {
            form.choose(asset.clone());
            assert_eq!(form.asset(), asset.as_deref());
        });
        frame(&mut host, true, |form| {
            form.edit(at(form, "most"), InputValue::Int(most));
        });
        assert_eq!(read(&mut host).error, None);
    }
    for round in ["now", "restarted"] {
        for (asset, most) in [
            (Some(mine.clone()), 3),
            (Some("OTHER".to_owned()), 9),
            (None, 7),
        ] {
            frame(&mut host, false, |form| form.choose(asset));
            assert_eq!(value(&mut host, "most"), InputValue::Int(most), "{round}");
        }
        host.restart(&home);
        host.prints(1, 3);
        open(&mut host);
    }
    host.buy();
    host.prints(4, 1);
    let answer = host.answers(0, 1).remove(0);
    let said = answer["answer"].to_string();
    assert!(said.contains("most 3 and 1"), "{said}");
    // Reset one: it follows the common value, the other keeps its own.
    frame(&mut host, false, |form| form.choose(Some(mine.clone())));
    frame(&mut host, true, LockInputsForm::reset);
    frame(&mut host, false, |_| {});
    assert_eq!(value(&mut host, "most"), InputValue::Int(7));
    frame(&mut host, false, |form| {
        form.choose(Some("OTHER".to_owned()))
    });
    assert_eq!(value(&mut host, "most"), InputValue::Int(9));
}

#[test]
fn a_counting_lock_takes_tighter_at_once_and_looser_waits_after_a_trade() {
    let _healthy = super::lock_count_tests::healthy();
    let home = ScratchDir::new("independent-counts");
    let mut host = opened(&home, PER_ASSET);
    let mine = host.account().lock_at().asset.to_owned();
    host.invoke(
        "trade.lock.script.count",
        &json!({ "script": S, "counts": true }),
    )
    .expect("counts");
    host.prints(4, 1);
    let set = |host: &mut Host, most: i64| {
        frame(host, true, |form| {
            form.edit(at(form, "most"), InputValue::Int(most));
        });
        host.desk.runtime.drain_tabs(&test_config());
        frame(host, false, |_| {});
        assert_eq!(read(host).error, None);
        in_force(host).common[0].clone()
    };
    assert_eq!(set(&mut host, 6), InputValue::Int(6), "a quiet day");
    host.buy();
    host.prints(5, 2);
    assert_eq!(set(&mut host, 4), InputValue::Int(4), "tighter");
    assert!(
        !read(&mut host)
            .note()
            .unwrap_or_default()
            .contains("starts tomorrow")
    );
    assert_eq!(set(&mut host, 8), InputValue::Int(4), "looser waits");
    assert_eq!(value(&mut host, "most"), InputValue::Int(8));
    let note = read(&mut host).note().unwrap_or_default();
    assert!(note.contains("starts tomorrow"), "{note}");
    let row = rows(&host.desk.runtime.watched_locks).remove(0);
    assert_eq!(row.state, "changes tomorrow");
    // Closed, so the day keeps its trade: the simulator's position ends here.
    let _ = host.account().close_position();
    host.prints(7, 2);
    host.restart(&home);
    assert_eq!(in_force(&host).common[0], InputValue::Int(4), "restarted");
    host.prints(1, 1);
    open(&mut host);
    assert_eq!(value(&mut host, "most"), InputValue::Int(8));
    assert_eq!(set(&mut host, 4), InputValue::Int(4), "taken back");
    assert_eq!(
        read(&mut host)
            .note()
            .map(|n| n.contains("starts tomorrow")),
        Some(false)
    );
    // For the asset alone.
    frame(&mut host, false, |form| form.choose(Some(mine.clone())));
    for (most, now) in [(2, 2), (9, 2)] {
        set(&mut host, most);
        let own = in_force(&host).assets[&mine]["most"].clone();
        assert_eq!(own, InputValue::Int(now), "own {most}");
    }
    // Back to the common 4 is looser than 2: it waits too.
    set(&mut host, 2);
    frame(&mut host, true, LockInputsForm::reset);
    frame(&mut host, false, |_| {});
    assert_eq!(value(&mut host, "most"), InputValue::Int(4));
    let own = in_force(&host).assets[&mine]["most"].clone();
    assert_eq!(own, InputValue::Int(2), "the reset loosens");
    // One without `looser` waits either way.
    frame(&mut host, false, |form| form.choose(None));
    for all in [0, 2] {
        frame(&mut host, true, |form| {
            form.edit(at(form, "all"), InputValue::Int(all));
        });
        assert_eq!(in_force(&host).common[1], InputValue::Int(1), "{all}");
    }
}

#[test]
fn a_refused_value_changes_nothing_and_can_be_put_right() {
    let _healthy = super::lock_count_tests::healthy();
    let home = ScratchDir::new("independent-refused");
    let mut host = opened(&home, ALL);
    let before = kept(&host);
    frame(&mut host, true, |form| {
        form.edit(0, InputValue::Int(9));
        form.edit(3, InputValue::Str("w".repeat(257)));
    });
    let form = read(&mut host);
    assert!(form.dirty() && form.error.is_some(), "{:?}", form.error);
    assert_eq!(kept(&host), before, "all or none");
    frame(&mut host, true, |form| {
        form.edit(3, InputValue::Str("w".repeat(256)));
    });
    assert_eq!(read(&mut host).error, None);
    assert_eq!(kept(&host)[0], InputValue::Int(9));
    host.invoke("trade.lock.script.stop", &json!({ "script": S }))
        .expect("stops");
    assert!(shown(&mut host).is_none(), "stopped: closed");
    assert!(shown(&mut host).is_none());
}

#[test]
fn a_draft_for_one_asset_is_not_stuck_when_the_text_takes_per_asset_away() {
    let _healthy = super::lock_count_tests::healthy();
    let home = ScratchDir::new("independent-edited");
    let text = |a: bool, b: bool| {
        format!(
            r#"lock("Two", {{}}, () => null);
input.int("A", 1, {{ key: "a", perAsset: {a} }});
input.int("B", 1, {{ key: "b", perAsset: {b} }});"#
        )
    };
    let mut host = opened(&home, &text(true, true));
    let mine = host.account().lock_at().asset.to_owned();
    frame(&mut host, false, |form| form.choose(Some(mine)));
    frame(&mut host, false, |form| form.edit(0, InputValue::Int(9)));
    write(&home, &text(false, true));
    host.invoke("trade.lock.script.watch", &json!({ "script": S }))
        .expect("a lock");
    frame(&mut host, true, |_| {});
    let refused = read(&mut host).error;
    frame(&mut host, false, LockInputsForm::reset);
    let form = read(&mut host);
    assert!(
        !form.dirty(),
        "after Reset still {}; Apply said {refused:?}; editable {}",
        form.call().input,
        form.editable(0)
    );
}

#[test]
fn reset_is_as_a_fresh_form_when_another_writer_set_the_default_on_purpose() {
    let _healthy = super::lock_count_tests::healthy();
    let home = ScratchDir::new("independent-set");
    let mut host = opened(&home, PER_ASSET);
    let set = json!({ "script": S, "values": { "all": { "type": "int", "value": 1 } } });
    host.invoke("trade.lock.script.inputs.set", &set)
        .expect("sets");
    frame(&mut host, false, LockInputsForm::reset);
    let open_one = read(&mut host).call().input;
    open(&mut host);
    frame(&mut host, false, LockInputsForm::reset);
    let fresh: Value = read(&mut host).call().input;
    assert_eq!(open_one, fresh);
}
