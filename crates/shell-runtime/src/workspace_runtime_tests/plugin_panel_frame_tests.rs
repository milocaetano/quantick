//! Frames never wait for a screen: what they paint and what a press is told
//! while a script has not answered.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use quantick_strategy::script_runtime::{Script, ScriptFault, ScriptLimits, ScriptRuntime};
use serde_json::{Value, json};

use super::*;
use crate::plugin_panel::Shown;
use crate::plugin_panel::load_tests::hear;
use crate::scripts::{PANEL_LIMITS, panel_script_runtime};

/// The panel's engine, holding the named hook of the screens marked `// held`
/// while shut.
#[derive(Default)]
struct Gate(Arc<Held>);

#[derive(Default)]
struct Held {
    hook: Mutex<Option<&'static str>>,
    open: Condvar,
    /// What each press that ran was told.
    pressed: Mutex<Vec<Value>>,
}

impl Gate {
    fn shut(&self, hook: Option<&'static str>) {
        *self.0.hook.lock().expect("gate") = hook;
        self.0.open.notify_all();
    }

    fn pressed(&self) -> Vec<Value> {
        self.0.pressed.lock().expect("gate").clone()
    }
}

impl ScriptRuntime for Gate {
    fn load(&self, source: &str, limits: ScriptLimits) -> Result<Box<dyn Script>, ScriptFault> {
        let inner = panel_script_runtime().load(source, limits)?;
        let gate = source.contains("// held").then(|| Arc::clone(&self.0));
        Ok(Box::new(Gated {
            inner,
            gate,
            held: Arc::clone(&self.0),
        }))
    }
}

struct Gated {
    inner: Box<dyn Script>,
    gate: Option<Arc<Held>>,
    held: Arc<Held>,
}

impl Script for Gated {
    fn call(&mut self, hook: &str, input: &Value, fuel: u64) -> Result<Value, ScriptFault> {
        if let Some(gate) = &self.gate {
            let shut = gate.hook.lock().expect("gate");
            drop(gate.open.wait_while(shut, |shut| *shut == Some(hook)));
        }
        if hook == "__press" {
            self.held.pressed.lock().expect("gate").push(input.clone());
        }
        self.inner.call(hook, input, fuel)
    }
}

/// A screen as tall as the panel is wide, plus one, with a lamp and a mark.
const HELD: &str = "// held
screen({ drawer(v) { return { height: v.width + 1, shapes: [] }; },
    marks() { return [{ id: 'm', price: 1, on: { shapes: [] } }]; },
    lamp() { return { word: 'open' }; }, press() {} });";

/// A workspace showing `screens`, each a plugin folder of its own, on `engine`.
fn host(home: &ScratchDir, screens: &[(&str, &str)], gate: Option<&'static Gate>) -> Host {
    let mut files = BTreeMap::new();
    for (id, source) in screens {
        home.write(
            format!("plugins/{id}/plugin.toml"),
            &format!(
                "schema = 1\nid = \"{id}\"\nname = \"{id}\"\nshort_name = \"{id}\"\n\
                 chip = \"R\"\nversion = \"0.1.0\"\ndescription = \"A test.\"\n\
                 capabilities = [\"scripts\"]\nscreen = [\"screen.js\"]\n"
            ),
        );
        let text = vec![("screen.js".to_owned(), (*source).to_owned())];
        files.insert((*id).to_owned(), Ok(text));
    }
    let found = Folders {
        plugins: PluginRegistry::discover(&home.path().join("plugins")),
        screens: files,
        ..Folders::read(None)
    };
    let mut host = Host::open(home);
    host.desk.runtime.plugin_panel.hold_folders(found);
    if let Some(gate) = gate {
        host.desk.runtime.plugin_panel.run_on(gate);
    }
    host
}

fn frame(host: &mut Host) -> Shown {
    shown(host, true, false).expect("a panel")
}

/// Paint frames until `done`.
fn until(host: &mut Host, done: impl Fn(&Host, &Shown) -> bool) -> Shown {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let shown = frame(host);
        if done(host, &shown) {
            return shown;
        }
        assert!(Instant::now() < deadline, "never: {:?}", shown.said);
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn height(shown: &Shown) -> f32 {
    shown.drawing.height
}

/// Each lamp's plugin and figures.
fn lamps(host: &Host) -> Vec<(String, String)> {
    let lamps = host.desk.runtime.plugin_panel.lamps("", "");
    let of = lamps.into_iter();
    of.map(|lamp| (lamp.plugin, format!("{}{}", lamp.word, lamp.figures)))
        .collect()
}

fn lamp(plugin: &str, says: &str) -> (String, String) {
    (plugin.to_owned(), says.to_owned())
}

#[test]
fn a_frame_paints_the_last_answer_and_says_when_it_is_too_old() {
    let home = ScratchDir::new("plugin-frame-last");
    let gate: &'static Gate = Box::leak(Box::default());
    gate.shut(Some("__drawer"));
    let mut host = host(&home, &[("range", HELD)], Some(gate));
    // The first paint: a plain loading state.
    let first = frame(&mut host);
    assert_eq!((height(&first), first.said), (32.0, None));
    gate.shut(None);
    let drawn = until(&mut host, |host, shown| {
        height(shown) == 1.0 && lamps(host) == [lamp("range", "open")]
    });

    gate.shut(Some("__drawer"));
    assert!(drawn.measure(300.0, 16.0));
    for _ in 0..3 {
        let kept = frame(&mut host);
        assert_eq!((height(&kept), kept.said), (1.0, None), "the last answer");
    }

    host.desk.runtime.plugin_panel.age(Duration::from_secs(1));
    let late = frame(&mut host);
    assert_eq!(height(&late), 1.0);
    let said = late.said.expect("said");
    assert!(said.contains("drew before"), "{said}");
    assert_eq!(lamps(&host), [lamp("range", "rangewaiting")]);
    assert_eq!(host.desk.runtime.plugin_panel.marks_shown(), 0);

    host.desk.runtime.plugin_panel.age(Duration::from_secs(2));
    let gone = frame(&mut host);
    assert_eq!(height(&gone), 32.0, "too old to paint");

    gate.shut(None);
    until(&mut host, |host, shown| {
        height(shown) == 301.0 && lamps(host) == [lamp("range", "open")]
    });
}

#[test]
fn a_press_during_a_run_runs_once_on_what_was_seen() {
    let home = ScratchDir::new("plugin-frame-press");
    let gate: &'static Gate = Box::leak(Box::default());
    let mut host = host(&home, &[("range", HELD)], Some(gate));
    until(&mut host, |host, shown| {
        height(shown) == 1.0 && host.desk.runtime.plugin_panel.idle()
    });
    gate.shut(Some("__drawer"));
    assert!(frame(&mut host).measure(300.0, 16.0));
    let seen = frame(&mut host);
    assert_eq!(height(&seen), 1.0);
    seen.act("go", None);
    for _ in 0..3 {
        frame(&mut host);
    }
    assert!(gate.pressed().is_empty(), "the screen is busy drawing");

    gate.shut(None);
    until(&mut host, |host, shown| {
        height(shown) == 301.0 && host.desk.runtime.plugin_panel.idle()
    });
    let pressed = gate.pressed();
    assert_eq!(pressed.len(), 1, "once, and not lost");
    assert_eq!(pressed[0]["view"]["width"], 0.0, "not the newer view");
}

#[test]
fn a_stuck_screen_delays_no_other() {
    let home = ScratchDir::new("plugin-frame-two");
    let gate: &'static Gate = Box::leak(Box::default());
    gate.shut(Some("__lamp"));
    let well = "screen({ drawer() {}, lamp() { return { word: 'fine' }; } });";
    let mut host = host(&home, &[("aaa", HELD), ("bbb", well)], Some(gate));
    until(&mut host, |host, _| lamps(host) == [lamp("bbb", "fine")]);
    host.desk.runtime.plugin_panel.age(Duration::from_secs(1));
    until(&mut host, |host, _| {
        lamps(host) == [lamp("aaa", "aaawaiting"), lamp("bbb", "fine")]
    });
    gate.shut(None);
}

#[test]
fn a_press_heard_on_another_chart_sends_nothing() {
    let home = ScratchDir::new("plugin-frame-moved");
    let gate: &'static Gate = Box::leak(Box::default());
    let switch = "// held
screen({ drawer() { return { height: 7, shapes: [] }; }, press() {
    return { memo: { sent: true }, do: { call: 'plugin.switch', input: {} } }; } });";
    let mut host = host(&home, &[("range", switch)], Some(gate));
    let seen = until(&mut host, |host, shown| {
        height(shown) == 7.0 && host.desk.runtime.plugin_panel.idle()
    });
    gate.shut(Some("__press"));
    // The second waits for the screen while the first's script runs.
    seen.act("go", None);
    seen.act("go", None);
    frame(&mut host);
    // Another chart by the time the script answers.
    host.desk
        .runtime
        .plugin_panel
        .on_chart((9, "OTHER".to_owned()));
    gate.shut(None);
    settle(&mut host);
    let said = host.desk.runtime.plugin_panel.said().expect("said");
    assert!(said.contains("chart changed"), "{said}");
    assert_eq!(host.desk.runtime.plugin_panel.memo(), json!({}), "not sent");
    let pressed = gate.pressed();
    assert_eq!(pressed.len(), 2);
    assert_eq!(pressed[1]["view"]["memo"], json!({}), "told what was seen");
}

#[test]
fn a_memo_is_kept_only_of_a_press_whose_calls_are_taken() {
    let home = ScratchDir::new("plugin-frame-memo");
    let asks = "screen({ drawer() {}, press(id) {
    if (id === 'refused') return { memo: { id }, do: { call: 'no.such.call', input: {} } };
    return { memo: { id } }; } });";
    let mut host = host(&home, &[("range", asks)], None);
    let mut pressed = |id: &str| {
        frame(&mut host);
        settle(&mut host);
        press(&mut host, id, None);
        settle(&mut host);
        host.desk.runtime.plugin_panel.memo()
    };
    assert_eq!(
        pressed("alone"),
        json!({ "id": "alone" }),
        "no calls: at once"
    );
    assert_eq!(pressed("refused"), json!({ "id": "alone" }), "refused");
}

#[test]
fn a_press_waits_for_a_frame_of_its_own_tab() {
    let home = ScratchDir::new("plugin-frame-windows");
    let gate: &'static Gate = Box::leak(Box::default());
    let asks = "// held
screen({ drawer() { return { height: 7, shapes: [] }; }, press() {
    return { do: { call: 'no.such.call', input: {} } }; } });";
    let mut host = host(&home, &[("range", asks)], Some(gate));
    let seen = until(&mut host, |host, shown| {
        height(shown) == 7.0 && host.desk.runtime.plugin_panel.idle()
    });
    gate.shut(Some("__press"));
    seen.act("go", None);
    frame(&mut host);
    let own = host.desk.runtime.plugin_panel.chart();
    // Another window's frame hears the answer first.
    let other = (own.0 + 1, "OTHER".to_owned());
    host.desk.runtime.plugin_panel.on_chart(other);
    gate.shut(None);
    let deadline = Instant::now() + Duration::from_secs(20);
    while host.desk.runtime.plugin_panel.waiting() == 0 {
        assert!(Instant::now() < deadline, "never answered");
        hear(&mut host);
    }
    assert_eq!(
        host.desk.runtime.plugin_panel.said(),
        None,
        "held, not sent"
    );
    host.desk.runtime.plugin_panel.on_chart(own);
    hear(&mut host);
    let said = host.desk.runtime.plugin_panel.said().expect("sent");
    assert!(said.contains("cannot call"), "{said}");
}

/// What running `source`'s `hook` in the frame itself takes, as frames did.
fn in_frame(source: &str, hook: &str) -> Duration {
    let engine = panel_script_runtime();
    let mut script = engine.load(source, PANEL_LIMITS).expect("loads");
    let started = Instant::now();
    let _ = script.call(hook, &Value::Null, PANEL_LIMITS.fuel);
    started.elapsed()
}

/// Reports what frames take beside a screen that spends its limit and one that
/// never returns, and what the same two calls take when a frame waits.
#[test]
fn frames_beside_slow_screens() {
    let home = ScratchDir::new("plugin-frame-time");
    let work = "function work() { const s = 'a'.repeat(100000); for (;;) s.indexOf('b'); }";
    let spin = "function spin() { for (;;) {} }";
    let waited = in_frame(work, "work") + in_frame(spin, "spin");
    let heavy = format!(
        "{work} screen({{ drawer() {{ work(); }}, lamp() {{ return {{ word: 'x' }}; }} }});"
    );
    let stuck = format!("{spin} screen({{ drawer() {{}}, lamp() {{ spin(); }} }});");
    let mut host = host(&home, &[("heavy", &heavy), ("stuck", &stuck)], None);
    let mut took = Vec::new();
    for _ in 0..120 {
        let started = Instant::now();
        let _ = shown(&mut host, true, false);
        took.push(started.elapsed());
        std::thread::sleep(Duration::from_millis(16));
    }
    took.sort_unstable();
    let (median, worst) = (took[took.len() / 2], took[took.len() - 1]);
    // Written to the handle, so a passing run shows it too.
    let report = format!(
        "FRAME_TIMES waiting in the frame: {waited:?}; frames now: median {median:?}, worst {worst:?}\n"
    );
    std::io::stderr()
        .write_all(report.as_bytes())
        .expect("told");
    assert!(worst < Duration::from_secs(1), "{worst:?}");
}
