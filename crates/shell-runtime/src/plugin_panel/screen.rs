//! One plugin's screen: its script on a thread of its own, what the window
//! asked it and what it last answered. The window asks and never waits.
//!
//! Contract: a screen has one question in flight. Presses go in the order
//! made, ahead of the next look; of the looks still waiting, the newest per
//! market wins. An answer is shown as current only while [`Screen::trust`]
//! says so. Owner: `quantick-shell-runtime`.

use std::collections::{BTreeMap, VecDeque};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::{Duration, Instant};

use quantick_strategy::script_runtime::{Script, ScriptFault, ScriptRuntime};
use quantick_ui_model::plugin_panel::{self as model, Drawing};
use quantick_ui_model::price_marks;
use serde_json::{Value, json};

use crate::scripts::PANEL_LIMITS;

/// A question unanswered this long: what the screen answered before is late.
pub(super) const LATE_AFTER: Duration = Duration::from_secs(1);
/// An answer nothing has confirmed for this long is not shown at all.
pub(super) const GONE_AFTER: Duration = Duration::from_secs(3);
/// The most calls one screen reads.
const MAX_READS: usize = 8;
/// The most presses that wait for one screen.
const MAX_PRESSES: usize = 16;

/// What the screen is run behind, on the first line of the first file so that
/// every line keeps its number.
const PRELUDE: &str = "var __screen; function screen(s) { __screen = s; } \
     function __reads() { return __screen.reads || []; } \
     function __drawer(view) { return __screen.drawer(view); } \
     function __press(p) { return __screen.press(p.id, p.value, p.view); } \
     function __has(name) { return typeof __screen[name] === 'function'; } \
     function __marks(view) { return __screen.marks(view); } \
     function __lamp(view) { return __screen.lamp(view) || null; } ";

/// A screen's files by name and text.
pub(super) type Files = Vec<(String, String)>;
/// The market a view is of: its symbol, and its asset as the locks name it.
pub(super) type Market = (String, String);
/// The chart a press is made on: its tab, and its symbol and order route.
pub(super) type Chart = (u64, String);

/// What the screen's thread is asked: first to load, then to make `calls`.
struct Job {
    load: Option<Files>,
    calls: Vec<(&'static str, Value)>,
}

/// Each answer up to the first fault.
struct Done {
    answers: Vec<Value>,
    fault: Option<String>,
}

/// The window's ends of the screen's thread.
struct Worker {
    jobs: Sender<Job>,
    done: Receiver<Done>,
}

/// What to tell the screen of one market.
pub(super) struct Question {
    pub market: Market,
    pub view: Value,
    /// The panel's line height, which the drawing is read by.
    pub line: f32,
}

/// One press, with what the user saw when making it.
pub(super) struct Press {
    pub id: String,
    pub value: Option<String>,
    pub view: Value,
    pub chart: Chart,
}

/// The question in flight.
enum Ask {
    Load,
    Marks(Question),
    Draw(Question),
    Press(Chart),
}

struct Busy {
    ask: Ask,
    since: Instant,
    /// The files asked about, so an answer of older ones is not kept.
    version: u64,
}

/// What `marks` and `lamp` last answered of one market.
pub(super) struct Marked {
    pub view: Value,
    /// `None` where the screen has no lamp.
    pub lamp: Option<Value>,
    pub marks: Vec<Value>,
    pub at: Instant,
}

/// What `drawer` last answered of one market.
pub(super) struct Drawn {
    pub view: Value,
    pub drawing: Drawing,
    pub at: Instant,
}

/// Whether an answer may be shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Trust {
    Fresh,
    /// The screen has owed an answer since: the old one is said to be old.
    Late,
    /// Too old to show.
    Gone,
}

/// What an answer asks of the window.
pub(super) enum Heard {
    Nothing,
    /// The screen loaded: look at once.
    Loaded,
    /// The answer of a press made on `chart`.
    Pressed {
        answer: Value,
        chart: Chart,
    },
}

/// One plugin's screen.
#[derive(Default)]
pub(super) struct Screen {
    pub id: String,
    files: Files,
    version: u64,
    worker: Option<Worker>,
    busy: Option<Busy>,
    load_due: bool,
    pub reads: Vec<String>,
    pub has_marks: bool,
    pub has_lamp: bool,
    /// Its files ran at least once, so `has_lamp` is what they declare.
    pub ran: bool,
    pub memo: Value,
    pub kept: BTreeMap<Market, Marked>,
    pub drawn: BTreeMap<Market, Drawn>,
    presses: VecDeque<Press>,
    want_marks: BTreeMap<Market, Question>,
    want_draw: BTreeMap<Market, Question>,
    pub fault: Option<String>,
}

impl Screen {
    #[cfg(test)]
    pub(super) fn new(id: String) -> Self {
        Self {
            id,
            ..Self::default()
        }
    }

    /// A screen stopped before it could load, its lamp as it was.
    pub(super) fn stopped(id: String, fault: String, has_lamp: bool, ran: bool) -> Self {
        Self {
            id,
            fault: Some(fault),
            has_lamp,
            ran,
            ..Self::default()
        }
    }

    /// Run `files`, unless it already does; `true` when presses made on the
    /// old ones were still waiting and are dropped.
    pub(super) fn load(&mut self, files: Files) -> bool {
        if self.files == files {
            return false;
        }
        let dropped = !self.presses.is_empty();
        self.version += 1;
        self.fault = None;
        self.load_due = true;
        self.forget();
        self.drawn.clear();
        self.presses.clear();
        if self.memo.is_null() {
            self.memo = json!({});
        }
        self.files = files;
        dropped
    }

    /// Drop every answer and question but the drawings.
    fn forget(&mut self) {
        self.kept.clear();
        self.want_marks.clear();
        self.want_draw.clear();
    }

    /// Whether it takes questions: its files loaded and nothing stopped it.
    pub(super) fn asks(&self) -> bool {
        self.fault.is_none() && !self.load_due && !self.loading()
    }

    fn loading(&self) -> bool {
        matches!(&self.busy, Some(Busy { ask: Ask::Load, .. }))
    }

    /// How long the question in flight has waited.
    pub(super) fn late(&self, now: Instant) -> bool {
        let since = self.busy.as_ref().map(|busy| busy.since);
        since.is_some_and(|since| now.saturating_duration_since(since) >= LATE_AFTER)
    }

    /// A question waits for its answer, or to be asked.
    fn owes(&self) -> bool {
        self.busy.is_some() || !self.want_marks.is_empty() || !self.want_draw.is_empty()
    }

    /// Whether an answer confirmed `at` may be shown now.
    pub(super) fn trust(&self, at: Instant, now: Instant) -> Trust {
        // An old one nothing newer was asked about waits for its next look.
        if now.saturating_duration_since(at) >= GONE_AFTER && self.owes() {
            Trust::Gone
        } else if self.late(now) {
            Trust::Late
        } else {
            Trust::Fresh
        }
    }

    /// Ask for the marks and the lamp `question` is of, unless the last answer
    /// or the one on its way was told the same.
    pub(super) fn want_marks(&mut self, question: Question, now: Instant) {
        let asked = match &self.busy {
            Some(Busy {
                ask: Ask::Marks(q),
                version,
                ..
            }) if q.market == question.market && *version == self.version => Some(&q.view),
            _ => None,
        };
        let kept = self.kept.get_mut(&question.market);
        let kept = kept.filter(|kept| kept.view == question.view);
        let same = kept.map(|kept| kept.at = now).is_some();
        if asked.map_or(same, |view| *view == question.view) {
            self.want_marks.remove(&question.market);
        } else {
            self.want_marks.insert(question.market.clone(), question);
        }
    }

    /// [`Self::want_marks`] for the drawer.
    pub(super) fn want_draw(&mut self, question: Question, now: Instant) {
        let asked = match &self.busy {
            Some(Busy {
                ask: Ask::Draw(q),
                version,
                ..
            }) if q.market == question.market && *version == self.version => Some(&q.view),
            _ => None,
        };
        let drawn = self.drawn.get_mut(&question.market);
        let drawn = drawn.filter(|drawn| drawn.view == question.view);
        let same = drawn.map(|drawn| drawn.at = now).is_some();
        if asked.map_or(same, |view| *view == question.view) {
            self.want_draw.remove(&question.market);
        } else {
            self.want_draw.insert(question.market.clone(), question);
        }
    }

    /// Queue `press`; `false` when the screen is stopped or too many wait.
    pub(super) fn press(&mut self, press: Press) -> bool {
        let takes = self.fault.is_none() && self.presses.len() < MAX_PRESSES;
        if takes {
            self.presses.push_back(press);
        }
        takes
    }

    /// Nothing is in flight or waits to be.
    #[cfg(test)]
    pub(super) fn idle(&self) -> bool {
        self.busy.is_none()
            && !self.load_due
            && self.presses.is_empty()
            && self.want_marks.is_empty()
            && self.want_draw.is_empty()
    }

    #[cfg(test)]
    pub(super) fn age(&mut self, ago: Duration) {
        if let Some(busy) = &mut self.busy {
            busy.since = busy.since.checked_sub(ago).unwrap_or(busy.since);
        }
        let marked = self.kept.values_mut().map(|kept| &mut kept.at);
        for at in marked.chain(self.drawn.values_mut().map(|drawn| &mut drawn.at)) {
            *at = at.checked_sub(ago).unwrap_or(*at);
        }
    }

    /// Hand the thread its next question, if it owes no answer.
    pub(super) fn ask_next(&mut self, engine: &'static dyn ScriptRuntime, now: Instant) {
        if self.busy.is_some() {
            return;
        }
        let (ask, job) = if std::mem::take(&mut self.load_due) {
            let calls = vec![
                ("__reads", Value::Null),
                ("__has", Value::from("marks")),
                ("__has", Value::from("lamp")),
            ];
            let load = Some(self.files.clone());
            (Ask::Load, Job { load, calls })
        } else if let Some(press) = self.presses.pop_front() {
            let input = json!({ "id": press.id, "value": press.value, "view": press.view });
            (Ask::Press(press.chart), Job::call(vec![("__press", input)]))
        } else if let Some((_, question)) = self.want_draw.pop_first() {
            let job = Job::call(vec![("__drawer", question.view.clone())]);
            (Ask::Draw(question), job)
        } else if let Some((_, question)) = self.want_marks.pop_first() {
            let marks = self.has_marks.then_some("__marks");
            let lamp = self.has_lamp.then_some("__lamp");
            let calls = marks.into_iter().chain(lamp);
            let calls = calls.map(|hook| (hook, question.view.clone())).collect();
            (Ask::Marks(question), Job::call(calls))
        } else {
            return;
        };
        if self.worker.is_none() {
            self.worker = Worker::start(engine);
        }
        let sent = self.worker.as_ref().map(|worker| worker.jobs.send(job));
        if matches!(sent, Some(Ok(()))) {
            let version = self.version;
            self.busy = Some(Busy {
                ask,
                since: now,
                version,
            });
        } else {
            self.stop("the screen's thread did not start".to_owned());
        }
    }

    /// Keep the answer that is in, if one is; never waits.
    pub(super) fn hear(&mut self) -> Heard {
        let Some(worker) = &self.worker else {
            return Heard::Nothing;
        };
        let done = match worker.done.try_recv() {
            Err(TryRecvError::Empty) => return Heard::Nothing,
            done => done.ok(),
        };
        let Some(busy) = self.busy.take() else {
            return Heard::Nothing;
        };
        let Some(Done { answers, fault }) = done else {
            self.stop("the screen's thread ended".to_owned());
            return Heard::Nothing;
        };
        let current = busy.version == self.version;
        let mut answers = answers.into_iter();
        let heard = match busy.ask {
            // Old files' answers say nothing of the new ones; a press was
            // made, so what it asks is still sent.
            Ask::Press(chart) => match answers.next() {
                Some(answer) => Heard::Pressed { answer, chart },
                None => Heard::Nothing,
            },
            _ if !current => return Heard::Nothing,
            Ask::Load => {
                let reads = answers.next();
                self.reads = reads
                    .and_then(|reads| serde_json::from_value(reads).ok())
                    .unwrap_or_default();
                self.reads.truncate(MAX_READS);
                let mut has = || answers.next() == Some(Value::Bool(true));
                self.has_marks = has();
                let has_lamp = has();
                if fault.is_none() {
                    (self.has_lamp, self.ran) = (has_lamp, true);
                } else if !self.ran {
                    // Never ran: only its text can say it meant to light one.
                    self.has_lamp = self.files.iter().any(|(_, text)| text.contains("lamp("));
                }
                Heard::Loaded
            }
            Ask::Marks(Question { market, view, .. }) => {
                let marks = self.has_marks.then(|| answers.next()).flatten();
                let lamp = self.has_lamp.then(|| answers.next()).flatten();
                if fault.is_none() {
                    let marks = marks.map(|answer| price_marks::read(&answer, &self.id));
                    let marked = Marked {
                        view,
                        lamp,
                        marks: marks.unwrap_or_default(),
                        at: busy.since,
                    };
                    self.kept.insert(market, marked);
                }
                Heard::Nothing
            }
            Ask::Draw(Question { market, view, line }) => {
                if let Some(answer) = answers.next() {
                    let drawn = Drawn {
                        view,
                        drawing: model::read(&answer, line),
                        at: busy.since,
                    };
                    self.drawn.insert(market, drawn);
                }
                Heard::Nothing
            }
        };
        if let Some(fault) = fault
            && current
        {
            self.stop(fault);
        }
        heard
    }

    /// A fault: marks and waiting questions go; the drawing stays, under the
    /// fault's words.
    fn stop(&mut self, fault: String) {
        self.fault = Some(fault);
        self.worker = None;
        self.busy = None;
        self.load_due = false;
        self.forget();
        self.presses.clear();
    }
}

impl Job {
    fn call(calls: Vec<(&'static str, Value)>) -> Self {
        Self { load: None, calls }
    }
}

impl Worker {
    /// A thread of its own; nothing joins it, and it ends once the screen is
    /// dropped and the call under way is answered. `None`: the OS refused.
    fn start(engine: &'static dyn ScriptRuntime) -> Option<Self> {
        let (jobs, asked) = channel();
        let (answer, done) = channel();
        let work = move || serve(engine, &asked, &answer);
        crate::threads::spawn_detached("quantick-plugin-screen", work).ok()?;
        Some(Self { jobs, done })
    }
}

/// The screen's thread: the one place a screen's script is called.
fn serve(engine: &'static dyn ScriptRuntime, jobs: &Receiver<Job>, done: &Sender<Done>) {
    let mut loaded: Option<(Box<dyn Script>, Files)> = None;
    while let Ok(job) = jobs.recv() {
        let mut fault = None;
        if let Some(files) = job.load {
            let texts: Vec<&str> = files.iter().map(|(_, text)| text.as_str()).collect();
            let source = format!("{PRELUDE}{}", texts.join("\n"));
            loaded = match engine.load(&source, PANEL_LIMITS) {
                Ok(script) => Some((script, files)),
                Err(why) => {
                    fault = Some(said(&why, &files));
                    None
                }
            };
        }
        let mut answers = Vec::new();
        for (hook, input) in job.calls {
            let Some((script, files)) = &mut loaded else {
                break;
            };
            match script.call(hook, &input, PANEL_LIMITS.fuel) {
                Ok(answer) => answers.push(answer),
                Err(why) => {
                    fault = Some(said(&why, files));
                    loaded = None;
                    break;
                }
            }
        }
        if done.send(Done { answers, fault }).is_err() {
            break;
        }
    }
}

/// `fault` of a screen made of `files`, at its file and line.
fn said(fault: &ScriptFault, files: &[(String, String)]) -> String {
    let lines = match fault {
        ScriptFault::Syntax { lines, .. } | ScriptFault::Thrown { lines, .. } => lines.as_slice(),
        _ => &[],
    };
    let Some(&(mut line)) = lines.first() else {
        return fault.to_string();
    };
    for (file, text) in files {
        let length = text.split('\n').count();
        if line <= length {
            return format!("{file} line {line}: {fault}");
        }
        line -= length;
    }
    fault.to_string()
}
