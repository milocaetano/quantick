//! Every lock over one chart in one list: the trading lock's rules, on or off,
//! and the lock scripts, also one that does not load, has no inputs, or was
//! stopped and counts until the next session date.
//!
//! Contract: it only reads. The rules in force and their day are
//! `quantick_paper::trading_lock`'s, a script's values in force and its answers
//! `quantick_session::lock_watch`'s, both for the day of the chart asked about,
//! a recording's own included. A lock that cannot answer says so and is never
//! shown as one with nothing to say. The rows are `trade.lock.list`'s, so what a
//! window shows and what the call answers are the same.

use std::borrow::BorrowMut;
use std::rc::Rc;

use quantick_control_handlers::lock_list::{
    Counts, ListedLock, LockKind, LockList, Said, Setting, Word,
};
use quantick_control_handlers::lock_script::{does_not_load, not_asked};
use quantick_control_wire::lock_script::LockFile;
use quantick_indicators::javascript::{JsError, LockAnswer, LockDeclaration};
use quantick_paper::PaperAccount;
use quantick_paper::plugin_api::settings::Part;
use quantick_paper::report::SessionSource;
use quantick_paper::trading_lock::{
    Answer, LockMode, LockReport, LockRule, LockRules, LockRulesState, RULE_FIELDS, RouteAsset,
    RouteLockView,
};
use quantick_session::lock_watch::Answered;
use quantick_session::lock_watch::counting::{CountingLock, StandingAnswer};
use quantick_session::lock_watch::inputs::{LockInputs, renamed, text};
use quantick_session::lock_watch::saved::WatchedLocks;
use quantick_session::paper::TabPaper;

use crate::discipline::{RuleRow, RulesForm};

/// What a rule says while nothing stands against an entry.
const STOP_ASKED: &str = "every entry needs a stop";
const STOP_WARNED: &str = "an entry without a stop is warned";
const NOT_FIRED: &str = "not fired today";
const NOT_REACHED: &str = "not tripped";
/// The loss basis among a rule's settings.
const BASIS: &str = "counted as";

/// The locks over the chart that trades on `paper`. `file` says what became of
/// the file a script was read from; it may read the disk.
#[must_use]
pub fn read<A: BorrowMut<PaperAccount>>(
    paper: &TabPaper<A>,
    locks: &WatchedLocks,
    file: impl Fn(&str, &str) -> LockFile,
) -> LockList {
    let account: &PaperAccount = paper.account().borrow();
    let replay = account.session_source() == SessionSource::Replay;
    let mut list = LockList {
        replay,
        account: Some(account.lock_at().route.id().to_owned()),
        list_problem: locks.problem(),
        ..LockList::default()
    };
    if let Some(lock) = account.trading_lock() {
        let (report, at) = (lock.report(), account.lock_at());
        // As an order there would hear it, the kill switch included.
        let standing = match lock.judge(at, None) {
            Answer::Pass | Answer::Trim { .. } => None,
            Answer::Warn(why) => Some((Word::Warns, why)),
            Answer::Refuse(why) => Some((Word::Refuses, why)),
        };
        let standing = standing.map(|(word, why)| {
            let text = why.sentence;
            let at_ms = None;
            (why.rule.id, Said { word, text, at_ms })
        });
        list.locks = rules(&report, at, standing.as_ref());
        list.standing = standing.map(|(_, said)| said);
    }
    let in_force = paper.counted_at().map_or_else(
        || locks.counting().in_force(),
        |(chart, day)| chart.in_force(&day),
    );
    let standing = paper.scripts_standing();
    let scripts = Scripts {
        locks,
        in_force: &in_force,
        standing: &standing,
        replay,
    };
    list.locks.extend(scripts.rows(file));
    list
}

/// The day at `at`, or its route's own while the asset has no row yet.
fn view<'a>(report: &'a LockReport, at: RouteAsset<'_>) -> Option<&'a RouteLockView> {
    let on = |asset: Option<&str>| {
        let mut views = report.routes.iter();
        views.find(|view| view.route == at.route.id() && view.asset.as_deref() == asset)
    };
    on(Some(at.asset)).or_else(|| on(None))
}

/// The rules judging `at`, on or off, with the one that is `standing` against
/// every entry. The others say nothing then: one of them may hold too.
fn rules(
    report: &LockReport,
    at: RouteAsset<'_>,
    standing: Option<&(&str, Said)>,
) -> Vec<ListedLock> {
    let view = view(report, at);
    let (today, next) = (&report.rules, report.wanted());
    let own = [today, next].map(|rules| rules.assets.contains_key(at.asset));
    // The asset's own section also while it is switched off, as its numbers are.
    let [now, then] = [today, next].map(|rules| rules.assets.get(at.asset).unwrap_or(rules));
    let problem = report.no_answer.map(|why| why.of_entry().sentence);
    let problem = problem.or_else(|| match &report.rules_file {
        LockRulesState::Unreadable { reason, .. } => {
            Some(format!("its rules file cannot be read: {reason}"))
        }
        LockRulesState::Read => None,
    });
    let unread = |why| format!("today's losses and locks may be missing: {why}");
    let problem = problem.or_else(|| report.day_unread.as_ref().map(unread));
    let rows = RulesForm::new(now).rows().into_iter();
    rows.map(|RuleRow { rule, row, .. }| {
        let on = on(now, rule);
        let says = match standing {
            Some((id, said)) => (*id == rule.id()).then(|| said.clone()),
            None => view.map(|view| quiet(rule, now, view)),
        };
        ListedLock {
            kind: LockKind::Rule,
            id: rule.id().to_owned(),
            name: rule.name().to_owned(),
            asset: own.contains(&true).then(|| at.asset.to_owned()),
            counts_today: counts(on, now.mode),
            counts_next: counts(self::on(then, rule), then.mode),
            settings: (row.parts.iter())
                .filter_map(|part| setting(part, now, then))
                .collect(),
            text_waits: false,
            file: None,
            now: says.filter(|_| on && problem.is_none()),
            last: None,
            problem: problem.clone(),
        }
    })
    .collect()
}

const fn counts(on: bool, mode: LockMode) -> Counts {
    match mode {
        _ if !on => Counts::Off,
        LockMode::Refuse => Counts::EveryAccount,
        LockMode::Warn => Counts::Warns,
    }
}

/// Whether `rule` acts under `rules`: the auto-flatten only past a day limit.
fn on(rules: &LockRules, rule: LockRule) -> bool {
    let acts = rule != LockRule::AutoFlatten || rules.is_on(LockRule::DailyLoss);
    rules.enabled && acts && rules.is_on(rule)
}

/// What `part` of a rule's sentence is set to.
fn setting(part: &Part, today: &LockRules, next: &LockRules) -> Option<Setting> {
    let set = |name: &str, title: &str, unit: &str, value: &dyn Fn(&LockRules) -> String| Setting {
        name: name.to_owned(),
        title: title.to_owned(),
        unit: (!unit.is_empty()).then(|| unit.to_owned()),
        today: Some(value(today)),
        next: Some(value(next)),
    };
    match *part {
        Part::Words(_) => None,
        Part::Number(key) => {
            let field = RULE_FIELDS.iter().find(|field| field.key == key)?;
            Some(set(key, field.label, field.unit, &|rules| {
                field.text(rules)
            }))
        }
        // The rules' one choice, as in the Discipline window.
        Part::Choice(key) => Some(set(key, BASIS, "", &|rules| {
            rules.daily_loss.basis.words().to_owned()
        })),
        Part::Flag(key, words) => {
            RulesForm::new(today).flag_mut(key)?;
            let flag = |rules: &LockRules| RulesForm::new(rules).flag_mut(key).map(|on| *on);
            Some(set(key, words, "", &|rules| {
                flag(rules).unwrap_or_default().to_string()
            }))
        }
    }
}

/// How `rule`, on under `rules`, stands on the day `view` while nothing is held
/// against every entry.
fn quiet(rule: LockRule, rules: &LockRules, view: &RouteLockView) -> Said {
    let text = match rule {
        LockRule::DailyLoss | LockRule::StopBudget => {
            let left = view.budget_left_points.as_deref().unwrap_or("0");
            format!("{} pts lost, {left} left", view.loss_points)
        }
        LockRule::AutoFlatten => NOT_FIRED.to_owned(),
        LockRule::MaxSize => match view.size_allowed_now.as_deref() {
            Some(size) if rules.mode == LockMode::Refuse => format!("up to {size} contracts now"),
            Some(size) => format!("warns over {size} contracts now"),
            None => String::new(),
        },
        LockRule::Stop if rules.mode == LockMode::Refuse => STOP_ASKED.to_owned(),
        LockRule::Stop => STOP_WARNED.to_owned(),
        LockRule::Pause => format!("{} losses in a row", view.losing_streak),
        LockRule::Cutoff => NOT_REACHED.to_owned(),
        LockRule::Manual => String::new(),
    };
    Said {
        word: Word::Allows,
        text,
        at_ms: None,
    }
}

/// A text of a lock that loads, with its values.
type Loaded<'a> = (&'a LockDeclaration, &'a LockInputs);

/// The lock scripts over one chart.
struct Scripts<'a> {
    locks: &'a WatchedLocks,
    /// Those an order there is asked at.
    in_force: &'a [Rc<CountingLock>],
    /// What each that says so holds against any entry there.
    standing: &'a [(String, Option<StandingAnswer>)],
    replay: bool,
}

/// One row as the saved list has it.
struct Wanted<'a> {
    id: &'a str,
    script: &'a str,
    asset: Option<&'a str>,
    source: &'a str,
    counts: bool,
    loaded: Result<Loaded<'a>, &'a JsError>,
    /// Why it is no longer asked, when it is not.
    not_asked: Option<String>,
}

impl Scripts<'_> {
    /// The rows listed, in the order they were enabled, those that do not load
    /// after them, and last the ones taken off or moved that still count.
    fn rows(&self, file: impl Fn(&str, &str) -> LockFile) -> Vec<ListedLock> {
        let watched = self.locks.watch.locks().iter().map(|lock| Wanted {
            id: &lock.id,
            script: &lock.script,
            asset: lock.asset.as_deref(),
            source: &lock.source,
            counts: lock.counts,
            loaded: Ok((&lock.declaration, &lock.inputs)),
            not_asked: not_asked(lock),
        });
        let broken = self.locks.broken().map(|(saved, fault)| Wanted {
            id: &saved.id,
            script: &saved.script,
            asset: saved.asset.as_deref(),
            source: &saved.source,
            counts: saved.counts,
            loaded: Err(fault),
            not_asked: None,
        });
        let wanted: Vec<_> = watched.chain(broken).collect();
        let same = |lock: &Wanted<'_>, own: &CountingLock| {
            (lock.id, lock.asset) == (&own.saved.id, own.saved.asset.as_deref())
        };
        let own = |lock: &Wanted<'_>| self.in_force.iter().find(|own| same(lock, own));
        let stopped = self.in_force.iter();
        let stopped = stopped.filter(|own| !wanted.iter().any(|lock| same(lock, own)));
        (wanted.iter())
            .map(|lock| self.row(Some(lock), own(lock), &file))
            .chain(stopped.map(|own| self.row(None, Some(own), &file)))
            .collect()
    }

    /// The row `wanted` from the next session date and in force as `own`: one
    /// of the two is there.
    fn row(
        &self,
        wanted: Option<&Wanted<'_>>,
        own: Option<&Rc<CountingLock>>,
        file: &impl Fn(&str, &str) -> LockFile,
    ) -> ListedLock {
        let saved = own.map(|own| &own.saved);
        let text = |of: Option<&str>| of.unwrap_or_default().to_owned();
        let id = text(wanted.map(|lock| lock.id).or(saved.map(|saved| &*saved.id)));
        let script = text((wanted.map(|lock| lock.script)).or(saved.map(|saved| &*saved.script)));
        let asset = match wanted {
            Some(lock) => lock.asset,
            None => saved.and_then(|saved| saved.asset.as_deref()),
        };
        let next = wanted.map(|lock| lock.loaded);
        // One only watched goes by what is wanted at once.
        let today = match own {
            Some(own) => Some(own.loaded.as_ref().map(|(lock, inputs)| (lock, inputs))),
            None => next,
        };
        let source = own.map(|own| &*own.source);
        let source = source.or(wanted.map(|lock| lock.source));
        let source = source.unwrap_or_default();
        let (now, last) = (self.standing(&id), self.last(&id, source));
        let fault = today.and_then(Result::err);
        let waiting = next
            .and_then(Result::err)
            .map(|fault| format!("from the next session date {}", does_not_load(fault)));
        // Every order still asks one that counts.
        let not_asked = wanted.filter(|lock| own.is_none() && !lock.counts);
        let not_asked = not_asked.and_then(|lock| lock.not_asked.clone());
        let title = |of: Option<Result<Loaded<'_>, &JsError>>| Some(of?.ok()?.0.title.clone());
        ListedLock {
            kind: LockKind::Script,
            name: (title(today).or_else(|| title(next))).unwrap_or_else(|| script.clone()),
            asset: asset.map(str::to_owned),
            counts_today: match own {
                Some(_) => Counts::EveryAccount,
                None => Counts::Watches,
            },
            counts_next: match wanted {
                None => Counts::Off,
                Some(lock) if lock.counts => Counts::EveryAccount,
                Some(_) => Counts::Watches,
            },
            settings: settings(today.and_then(Result::ok), next.and_then(Result::ok)),
            text_waits: wanted.is_some_and(|lock| lock.source != source),
            file: Some(file(&script, source)),
            now,
            last,
            problem: fault.map(does_not_load).or(waiting).or(not_asked),
            id,
        }
    }

    /// What the row `id` holds against any entry on the chart, without an order.
    fn standing(&self, id: &str) -> Option<Said> {
        let mut asked = self.standing.iter();
        let (_, said) = asked.find(|(lock, _)| lock == id)?;
        Some(said_of(said.as_ref()?, None))
    }

    /// What the text `source` of the row `id` answered last about an order on a
    /// recording, or on a live chart, whichever this is.
    fn last(&self, id: &str, source: &str) -> Option<Said> {
        let of = |answered: &&Answered| {
            answered.row == id && *answered.source == *source && answered.replay == self.replay
        };
        let last = self.locks.watch.after(0).filter(of).last()?;
        Some(said_of(&last.answer, Some(last.utc_ms)))
    }
}

fn said_of(answer: &StandingAnswer, at_ms: Option<i64>) -> Said {
    let (word, text) = match answer {
        Ok(LockAnswer::Nothing) => (Word::Allows, String::new()),
        Ok(LockAnswer::Warn(why, _)) => (Word::Warns, why.clone()),
        Ok(LockAnswer::Trim { quantity, reason }) => (
            Word::Trims,
            format!("to {}: {reason}", quantity.normalize()),
        ),
        Ok(LockAnswer::Refuse(why, _)) => (Word::Refuses, why.clone()),
        Err(fault) => (Word::NoAnswer, fault.to_string()),
    };
    Said { word, text, at_ms }
}

/// Every input of `today` and of `next`. One given another name keeps its row.
fn settings(today: Option<Loaded<'_>>, next: Option<Loaded<'_>>) -> Vec<Setting> {
    let mut rows = Vec::new();
    let mut paired = Vec::new();
    for (at, spec) in inputs(today) {
        let named = next.map(|(lock, _)| renamed(lock, spec));
        let then = inputs(next).find(|(_, spec)| Some(*spec) == named.as_deref());
        let then = then.map(|(at, _)| at);
        paired.extend(then);
        rows.extend(put(today.map(|today| (today, at)), next.zip(then)));
    }
    for (at, _) in inputs(next).filter(|(at, _)| !paired.contains(at)) {
        rows.extend(put(None, next.map(|next| (next, at))));
    }
    rows
}

/// The inputs of a lock by name, each with its place.
fn inputs(of: Option<Loaded<'_>>) -> impl Iterator<Item = (usize, &str)> {
    let specs = of.into_iter().flat_map(|(lock, _)| &lock.inputs);
    specs.map(|spec| spec.name()).enumerate()
}

/// One input, by its place in the text of today and of tomorrow.
fn put(today: Option<(Loaded<'_>, usize)>, next: Option<(Loaded<'_>, usize)>) -> Option<Setting> {
    let ((lock, _), at) = next.or(today)?;
    let value = |of: Option<(Loaded<'_>, usize)>| {
        let ((_, inputs), at) = of?;
        inputs.values.get(at).map(text)
    };
    let (spec, details) = (&lock.inputs[at], lock.details.get(at));
    Some(Setting {
        name: spec.name().to_owned(),
        title: spec.title().to_owned(),
        unit: details.and_then(|details| details.unit.clone()),
        today: value(today),
        next: value(next),
    })
}

#[cfg(test)]
#[path = "lock_list_tests.rs"]
mod tests;
