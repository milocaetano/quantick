//! The trading lock as the trader sees it: the toolbar's day signal, the day
//! card it opens, the Discipline window's rules form (`form.rs`), and the
//! banner while the rules file does not read (`unreadable.rs`).
//!
//! Presentation only. Every decision - what stands, how much is left, which
//! rule refused - is `quantick_paper::trading_lock`'s, read through its
//! [`LockReport`], the same read `trade.lock.read` answers. The app paints
//! these values and maps a [`Tone`] to its palette; it decides nothing.

use quantick_engine::civil::fmt_duration;
use quantick_engine::display::display_decimal;
use quantick_paper::PaperAccount;
use quantick_paper::route::{KillNotice, RouteTone};
use quantick_paper::trading_lock::{
    EditTakesEffect, LockMode, LockReport, LockRule, LockRules, LossBasis, RouteLockView,
};

mod change;
mod form;
pub mod unreadable;

#[cfg(test)]
mod tests;

pub use change::{Change, NOT_RESTORED, NOT_SAVED, RESTORE_UNREAD, SAVE_UNREAD};
pub use form::{Part, RuleRow, RulesForm};
pub use unreadable::UnreadableBanner;

/// The share of the day's loss limit from which the signal turns red.
pub const NEAR_SHARE: f64 = 0.7;
/// What every surface says about when an edit takes effect, once today has
/// activity.
pub const NEXT_SESSION_NOTE: &str = "Rule changes start tomorrow.";
/// The same while today has no activity yet.
pub const TODAY_NOTE: &str = "Rule changes apply now, while flat until the day's first trade.";
/// The card's note while an edit waits for the next session.
pub const EDITED_NOTE: &str = "Your edited rules start tomorrow.";
/// The Discipline window's footer.
pub const FOOTER: &str = "Changes apply now while you are flat and before the day's first trade; otherwise tomorrow. Loosening a rule cannot unlock today. The day ends at midnight in the app's time zone.";
/// The routes the lock judges; the window shows them, and no switch turns
/// one off.
pub const ROUTES_NOTE: &str = "The lock judges SIM, DEMO and REAL alike.";
/// The trader's own lock, on the day card and in the Discipline window.
pub const LOCK_NOW: &str = "Lock now";
/// What it does, on hover.
pub const LOCK_NOW_HOVER: &str = "No more entries on this chart's route and asset until the next \
     session; closes still go. It cannot be undone today.";
/// The two modes, in the window's words.
pub const MODES: [(LockMode, &str); 2] = [
    (LockMode::Refuse, "refuse the order"),
    (LockMode::Warn, "warn only"),
];
/// The three ways the daily loss is counted, in the window's order.
pub const BASES: [LossBasis; 3] = [LossBasis::Net, LossBasis::Gross, LossBasis::Peak];

/// The signal's colour, which the app maps to its palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// Grey: a normal day.
    Calm,
    /// Red outline: the day's loss passed [`NEAR_SHARE`] of its limit.
    Near,
    /// Blue: a pause after a losing run is running.
    Pause,
    /// Solid red: a rule stands against every entry for the day.
    Locked,
}

impl Tone {
    /// The tone's colour on a `dark` or light window: the REAL route's red,
    /// the DEMO route's blue, and `None` for the window's quiet ink. Never
    /// gold, ochre or orange.
    #[must_use]
    pub const fn rgb(self, dark: bool) -> Option<[u8; 3]> {
        match (self, dark) {
            (Self::Calm, _) => None,
            // Locked is a fill under white ink, so it keeps the deep red.
            (Self::Near, false) | (Self::Locked, _) => RouteTone::Real.rgb(),
            (Self::Near, true) => Some([0xE5, 0x6A, 0x6A]),
            (Self::Pause, false) => RouteTone::Demo.rgb(),
            (Self::Pause, true) => Some([0x7F, 0xA8, 0xE8]),
        }
    }
}

/// The toolbar's day signal: a padlock, a word, a bar and the figures.
#[derive(Debug, Clone, PartialEq)]
pub struct Signal {
    pub tone: Tone,
    /// `DAY`, `PAUSE 02:41`, `LOCKED`, or `WARNING` when a warn-mode rule stands.
    pub label: String,
    /// How much of the day's loss limit is used, `0..=1`; `None` while that
    /// rule is off or a rule already stands.
    pub fill: Option<f32>,
    /// `-340 / -1200`, or the day's result while the loss rule is off.
    pub figures: String,
    /// The hover: why entries stop, or what a click opens.
    pub hover: String,
}

impl Signal {
    /// The lamp the toolbar paints for this signal on a `dark` or light
    /// window: its shape is `quantick_appearance::chrome_scene::lamp`'s.
    #[must_use]
    pub fn lamp(&self, dark: bool) -> quantick_appearance::chrome_scene::Lamp<'_> {
        quantick_appearance::chrome_scene::Lamp {
            tone: self.tone.rgb(dark),
            locked: self.tone == Tone::Locked,
            word: &self.label,
            figures: &self.figures,
            fill: self.fill,
        }
    }
}

/// One line of the day card: a name, its value and a quieter detail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardRow {
    pub label: &'static str,
    pub value: String,
    pub detail: String,
}

/// The card a click on the signal opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DayCard {
    /// The route the toolbar trades on, `SIM`, `DEMO` or `REAL`, and whether
    /// the day is a recording's.
    pub route: String,
    pub rows: Vec<CardRow>,
    /// Why entries are locked or warned, while a rule stands.
    pub why: Option<String>,
    /// Every route's day in one line each.
    pub routes: Vec<String>,
    /// When edits take effect, and whether one is waiting.
    pub note: String,
}

/// The signal and its card, for the route in view.
#[derive(Debug, Clone, PartialEq)]
pub struct DayView {
    pub signal: Signal,
    /// `None` while every rule is off and only the kill switch shows.
    pub card: Option<DayCard>,
}

impl DayView {
    /// The day on the route and asset `account` trades, by the lock it
    /// answers to; `None` without a lock or while every rule is off.
    #[must_use]
    pub fn of_account(account: &PaperAccount) -> Option<Self> {
        let lock = account.trading_lock()?;
        let at = account.lock_at();
        Self::of(&lock.report(), at.route.id(), at.asset)
    }

    /// The day on `route` (`sim`, `demo`, `real`) and `asset` (empty for the
    /// route's own row); `None` hides the signal: every rule is off today
    /// and for the next session, and nothing locks it.
    #[must_use]
    pub fn of(report: &LockReport, route: &str, asset: &str) -> Option<Self> {
        let view = (report.routes.iter()).find(|view| {
            view.route == route && view.asset.as_deref().unwrap_or_default() == asset
        })?;
        let next_on = report.next_rules.as_ref().is_some_and(LockRules::any_on);
        if !report.rules.any_on() && !next_on && !view.locked && !view.manual {
            return None;
        }
        let rules = report.rules.for_asset(asset);
        Some(Self {
            signal: signal(rules, view),
            card: Some(card(report, rules, view)),
        })
    }

    /// The day with the kill switch over it for as long as it is on, with or
    /// without a day to show: the signal says it, locked.
    #[must_use]
    pub fn under_kill(day: Option<Self>, kill: Option<&KillNotice>) -> Option<Self> {
        let Some(kill) = kill else { return day };
        let card = day.and_then(|day| day.card).map(|mut card| {
            let day = card.why.map(|why| format!(" {why}"));
            card.why = Some(kill.sentence.clone() + &day.unwrap_or_default());
            card
        });
        let signal = Signal {
            tone: Tone::Locked,
            label: "KILL SWITCH".to_owned(),
            fill: None,
            figures: kill.state.word().to_owned(),
            hover: kill.sentence.clone(),
        };
        Some(Self { signal, card })
    }
}

fn signal(rules: &LockRules, view: &RouteLockView) -> Signal {
    let loss = &rules.daily_loss;
    let limit = loss.enabled.then(|| display_decimal(loss.limit_points));
    let used = number(&view.loss_points);
    let share = limit
        .as_deref()
        .map(|limit| used / number(limit).max(f64::MIN_POSITIVE));
    // The lock names the rule that stands; a pause shows only while it is
    // that rule.
    let (tone, label) = match (view.rule, view.pause_left_ms) {
        (Some(LockRule::Pause), Some(left)) => (Tone::Pause, format!("PAUSE {}", clock(left))),
        // The trader's own lock refuses in warn mode too.
        (Some(LockRule::Manual), _) => (Tone::Locked, "LOCKED".to_owned()),
        (Some(_), _) if rules.mode == LockMode::Warn => (Tone::Locked, "WARNING".to_owned()),
        (Some(_), _) => (Tone::Locked, "LOCKED".to_owned()),
        // The lock cannot answer: it names no rule.
        (None, _) if view.locked => (Tone::Locked, "LOCKED".to_owned()),
        (None, _) if share.is_some_and(|share| share >= NEAR_SHARE) => {
            (Tone::Near, "DAY".to_owned())
        }
        (None, _) => (Tone::Calm, "DAY".to_owned()),
    };
    let figures = match &limit {
        Some(limit) if tone == Tone::Locked => {
            format!("day {} / -{limit}", minus(&view.loss_points))
        }
        Some(limit) => format!("{} / -{limit}", minus(&view.loss_points)),
        None => format!("day {}", signed(&view.result_points)),
    };
    Signal {
        fill: share
            .filter(|_| tone != Tone::Locked)
            .map(|share| share.clamp(0.0, 1.0) as f32),
        hover: view.why.clone().unwrap_or_else(|| {
            "today's discipline - click for the day card and the rules".to_owned()
        }),
        tone,
        label,
        figures,
    }
}

fn card(report: &LockReport, rules: &LockRules, view: &RouteLockView) -> DayCard {
    let off = || ("off".to_owned(), "this rule is off today".to_owned());
    let refused = match rules.mode {
        LockMode::Refuse => "refused",
        LockMode::Warn => "warned",
    };
    let loss = &rules.daily_loss;
    let (loss_value, loss_detail) = if loss.enabled {
        let left = view.budget_left_points.as_deref().unwrap_or("0");
        (
            format!(
                "{} of -{} pts",
                minus(&view.loss_points),
                display_decimal(loss.limit_points)
            ),
            format!(
                "{left} pts left before the day locks - counted as {}",
                basis(loss.basis)
            ),
        )
    } else {
        off()
    };
    let (size_value, size_detail) = match view.size_allowed_now.as_deref() {
        Some("0") => (
            "no entries".to_owned(),
            if view.rule.is_some() {
                "a rule stands against every entry"
            } else {
                "the lock cannot answer"
            }
            .to_owned(),
        ),
        Some(contracts) => (
            format!("up to {contracts} contracts"),
            "open, working and in-flight orders count".to_owned(),
        ),
        None => off(),
    };
    let stop = &rules.stop;
    let (stop_value, stop_detail) = if stop.enabled {
        (
            format!(
                "required, at most {} pts per contract",
                display_decimal(stop.max_points_per_contract)
            ),
            format!("an entry without one is {refused}"),
        )
    } else {
        off()
    };
    let pause = &rules.pause;
    let (pause_value, pause_detail) = if pause.enabled {
        (
            format!(
                "{} min after {} losing positions",
                pause.minutes, pause.after_losses
            ),
            view.pause_left_ms.map_or_else(
                || "none running".to_owned(),
                |left| format!("{} left", clock(left)),
            ),
        )
    } else {
        off()
    };
    let row = |label, (value, detail)| CardRow {
        label,
        value,
        detail,
    };
    let mode = match rules.mode {
        LockMode::Refuse => ("refuse the order", "a breach refuses the order whole"),
        LockMode::Warn => ("warn only", "a breach lets the order go and says so"),
    };
    DayCard {
        route: if report.replay {
            format!("{} · replay", label(view))
        } else {
            label(view)
        },
        rows: vec![
            row(
                "Result",
                (
                    signed(&view.result_points),
                    "pts x contracts, today".to_owned(),
                ),
            ),
            row("Day loss", (loss_value, loss_detail)),
            row("Size now", (size_value, size_detail)),
            row("Stop", (stop_value, stop_detail)),
            row("Pause after losses", (pause_value, pause_detail)),
            row(
                "Losing run",
                (
                    format!("{} in a row", view.losing_streak),
                    "losing closes in a row; a win or a pause starts it over".to_owned(),
                ),
            ),
            row("When a rule trips", (mode.0.to_owned(), mode.1.to_owned())),
        ],
        why: view.why.clone(),
        routes: report.routes.iter().map(route_line).collect(),
        note: if report.next_rules.is_some() {
            EDITED_NOTE
        } else if report.edit_takes_effect == EditTakesEffect::Today {
            TODAY_NOTE
        } else {
            NEXT_SESSION_NOTE
        }
        .to_owned(),
    }
}

/// `REAL WIN`, or `SIM` for a route's own row.
fn label(view: &RouteLockView) -> String {
    let route = view.route.to_uppercase();
    match &view.asset {
        Some(asset) => format!("{route} {asset}"),
        None => route,
    }
}

/// `SIM  day -340 - locked`.
fn route_line(view: &RouteLockView) -> String {
    let state = match (view.rule, view.pause_left_ms) {
        (Some(LockRule::Pause), Some(left)) => format!(" - pause {}", clock(left)),
        (Some(_), _) => " - locked".to_owned(),
        (None, _) if view.locked => " - locked".to_owned(),
        (None, _) => String::new(),
    };
    format!(
        "{}  day {}{state}",
        label(view),
        signed(&view.result_points)
    )
}

/// How the daily loss is counted, in the window's words.
#[must_use]
pub const fn basis(basis: LossBasis) -> &'static str {
    match basis {
        LossBasis::Net => "net result",
        LossBasis::Gross => "gross losses",
        LossBasis::Peak => "fall from the day's best",
    }
}

/// What is left of a lock, rounded up so the last second still shows `00:01`.
fn clock(left_ms: i64) -> String {
    fmt_duration(left_ms + 999)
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
