//! The trading lock's lamp in the top bar, the day card a click on it opens and
//! the words of its rules in the Discipline window.
//!
//! The rules, the locked day and every refusal are quantick's; nothing here
//! decides whether an order goes.

use quantick_plugin_api::plugin::Plugin;
use quantick_plugin_api::top_bar::{
    Act, Card, Day, Facts, LOCK, LOCK_OPEN, Lamp, RouteToday, Row, Tone, TopBar,
};

mod settings;

/// This plugin, as quantick lists it.
pub const PLUGIN: Plugin = Plugin::new("trading-lock", "Trading lock", env!("CARGO_PKG_VERSION"))
    .top_bar(&DayLamp)
    .settings(&settings::RULES)
    .calls(&[OPEN_WINDOW, LOCK_NOW, SET, RESTORE]);

/// The share of the day's loss limit from which the lamp turns red.
const NEAR_SHARE: f64 = 0.7;

const LOCK_NOW: &str = "trade.lock.lock_now";
const OPEN_WINDOW: &str = "window.open";
/// The Discipline window's Save and Restore.
const SET: &str = "trade.lock.set";
const RESTORE: &str = "trade.lock.restore_last_good";
/// The card's buttons, from the right.
const ACTS: [Act; 2] = [
    Act {
        label: "Discipline rules…",
        hover: None,
        call: OPEN_WINDOW,
        input: &[("id", "discipline")],
    },
    Act {
        label: "Lock now",
        hover: Some(
            "No more entries on this chart's route and asset until tomorrow; \
             closes still go. It cannot be undone today.",
        ),
        call: LOCK_NOW,
        input: &[],
    },
];

/// The rule ids the lamp words differ for.
const PAUSE: &str = "pause";
const MANUAL: &str = "manual";

/// The day the lock keeps, as a lamp.
#[derive(Debug, Clone, Copy)]
struct DayLamp;

impl TopBar for DayLamp {
    fn lamp(&self, facts: &Facts) -> Option<Lamp> {
        facts.day.as_ref().map(lamp)
    }
}

fn lamp(day: &Day) -> Lamp {
    let here = &day.here;
    let limit = day.loss_limit.as_deref();
    let share = limit.map(|limit| number(&here.loss) / number(limit).max(f64::MIN_POSITIVE));
    // The lock names the rule that stands; a pause shows only while it is
    // that rule.
    let (tone, word) = match (here.rule, here.pause_left_ms) {
        (Some(PAUSE), Some(left)) => (Tone::Wait, format!("PAUSE {}", clock(left))),
        // The trader's own lock refuses in warn mode too.
        (Some(rule), _) if rule != MANUAL && day.warns => (Tone::Stop, "WARNING".to_owned()),
        (Some(_), _) => (Tone::Stop, "LOCKED".to_owned()),
        // The lock cannot answer: it names no rule.
        (None, _) if here.locked => (Tone::Stop, "LOCKED".to_owned()),
        (None, _) if share.is_some_and(|share| share >= NEAR_SHARE) => {
            (Tone::Near, "DAY".to_owned())
        }
        (None, _) => (Tone::Calm, "DAY".to_owned()),
    };
    let stop = tone == Tone::Stop;
    let figures = match limit {
        Some(limit) if stop => format!("day {} / -{limit}", minus(&here.loss)),
        Some(limit) => format!("{} / -{limit}", minus(&here.loss)),
        None => format!("day {}", signed(&here.result)),
    };
    Lamp {
        id: "trading-lock",
        icon: if stop { LOCK } else { LOCK_OPEN },
        fill: share
            .filter(|_| !stop)
            .map(|share| share.clamp(0.0, 1.0) as f32),
        hover: here.why.clone().unwrap_or_else(|| {
            "today's discipline - click for the day card and the rules".to_owned()
        }),
        tone,
        word,
        figures,
        card: Some(card(day)),
    }
}

fn card(day: &Day) -> Card {
    let here = &day.here;
    let off = || ("off".to_owned(), "this rule is off today".to_owned());
    let loss = day.loss_limit.as_ref().map_or_else(off, |limit| {
        let left = here.loss_left.as_deref().unwrap_or("0");
        (
            format!("{} of -{limit} pts", minus(&here.loss)),
            format!(
                "{left} pts left before the day locks - counted as {}",
                day.loss_basis
            ),
        )
    });
    let size = match here.size_allowed.as_deref() {
        Some("0") if here.rule.is_some() => (
            "no entries".to_owned(),
            "a rule stands against every entry".to_owned(),
        ),
        Some("0") => ("no entries".to_owned(), "the lock cannot answer".to_owned()),
        Some(contracts) => (
            format!("up to {contracts} contracts"),
            "open, working and in-flight orders count".to_owned(),
        ),
        None => off(),
    };
    let refused = if day.warns { "warned" } else { "refused" };
    let stop = day.stop_limit.as_ref().map_or_else(off, |limit| {
        (
            format!("required, at most {limit} pts per contract"),
            format!("an entry without one is {refused}"),
        )
    });
    let pause = day.pause.map_or_else(off, |(losses, minutes)| {
        (
            format!("{minutes} min after {losses} losing positions"),
            here.pause_left_ms.map_or_else(
                || "none running".to_owned(),
                |left| format!("{} left", clock(left)),
            ),
        )
    });
    let (trips, breach) = if day.warns {
        ("warn only", "a breach lets the order go and says so")
    } else {
        ("refuse the order", "a breach refuses the order whole")
    };
    let row = |label, (value, detail)| Row {
        label,
        value,
        detail,
    };
    Card {
        title: "DISCIPLINE · TODAY",
        place: if day.replay {
            format!("{} · replay", here.place)
        } else {
            here.place.clone()
        },
        rows: vec![
            row(
                "Result",
                (signed(&here.result), "pts x contracts, today".to_owned()),
            ),
            row("Day loss", loss),
            row("Size now", size),
            row("Stop", stop),
            row("Pause after losses", pause),
            row(
                "Losing run",
                (
                    format!("{} in a row", here.losing_streak),
                    "losing closes in a row; a win or a pause starts it over".to_owned(),
                ),
            ),
            row("When a rule trips", (trips.to_owned(), breach.to_owned())),
        ],
        why: here.why.clone(),
        lines: day.routes.iter().map(route_line).collect(),
        note: if day.edited {
            "Your edited rules start tomorrow."
        } else if day.edits_today {
            "Rule changes apply now, while flat until the day's first trade."
        } else {
            "Rule changes start tomorrow."
        }
        .to_owned(),
        acts: ACTS.to_vec(),
    }
}

/// `SIM  day -340 - locked`.
fn route_line(route: &RouteToday) -> String {
    let state = match (route.rule, route.pause_left_ms) {
        (Some(PAUSE), Some(left)) => format!(" - pause {}", clock(left)),
        (Some(_), _) => " - locked".to_owned(),
        (None, _) if route.locked => " - locked".to_owned(),
        (None, _) => String::new(),
    };
    format!("{}  day {}{state}", route.place, signed(&route.result))
}

/// What is left of a lock, rounded up so the last second still shows `00:01`:
/// `1:04:12` from an hour on.
fn clock(left_ms: i64) -> String {
    let seconds = (left_ms + 999).max(0) / 1_000;
    let (hours, minutes, seconds) = (seconds / 3_600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes:02}:{seconds:02}")
    }
}

/// A loss as the trader reads it: `-340`, and `0` for none.
fn minus(points: &str) -> String {
    if number(points) == 0.0 {
        "0".to_owned()
    } else {
        format!("-{points}")
    }
}

/// A result with its sign: `+120`, `-340`, `0`.
fn signed(points: &str) -> String {
    if number(points) > 0.0 {
        format!("+{points}")
    } else {
        points.to_owned()
    }
}

fn number(points: &str) -> f64 {
    points.parse().unwrap_or(0.0)
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
