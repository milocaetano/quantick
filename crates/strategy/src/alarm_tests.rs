use super::*;

fn progress(done: i64, target: i64) -> Option<BarProgress> {
    Some(BarProgress {
        done: Decimal::from(done),
        target: Decimal::from(target),
    })
}

fn share(percent: i64) -> AlarmWhen {
    AlarmWhen::at_share(Decimal::new(percent, 2))
}

fn at_share_once_per_bar(percent: i64) -> SignalAlarm {
    SignalAlarm::new(AlarmParams {
        when: share(percent),
        repeat: RepeatPolicy::OncePerBar,
    })
}

/// The trader's own example: a 2000-tick chart set to 70% starts
/// judging past tick 1400, and not one print earlier.
#[test]
fn a_seventy_percent_gate_opens_at_tick_1400_of_2000() {
    let mut alarm = at_share_once_per_bar(70);
    assert_eq!(alarm.on_forming(true, progress(1399, 2000), 0), None);
    assert_eq!(
        alarm.on_forming(true, progress(1400, 2000), 0),
        Some(AlarmEvent::Preview)
    );
}

/// The cheap gate the per-print path consults and the judgement itself
/// answer the same question — they are one predicate, so a caller that
/// skips the check cannot get a different outcome, only a slower one.
#[test]
fn the_cheap_gate_and_the_judgement_never_disagree() {
    for done in [0_i64, 699, 700, 1399, 1400, 2000] {
        let checked = at_share_once_per_bar(70);
        let mut unchecked = at_share_once_per_bar(70);
        let wants = checked.wants_forming_check(progress(done, 2000), 0);
        let judged = unchecked.on_forming(true, progress(done, 2000), 0);
        assert_eq!(
            wants,
            judged.is_some(),
            "the gate said {wants} and the judgement said {judged:?} at {done}/2000"
        );
    }
}

/// A bar rule running toward no fixed threshold has no honest share, so
/// the gate stays shut and the alarm waits for the close.
#[test]
fn an_adaptive_bar_rule_never_opens_the_share_gate() {
    let mut alarm = at_share_once_per_bar(70);
    assert!(!alarm.wants_forming_check(None, 0));
    assert_eq!(alarm.on_forming(true, None, 0), None);
    // Nor does a rule reporting a zero target — a share of nothing.
    assert_eq!(alarm.on_forming(true, progress(10, 0), 0), None);
    // The close still speaks.
    assert_eq!(alarm.on_closed(true, 0), Some(AlarmEvent::Confirmed));
}

/// An on-close alarm never judges a forming bar, however far along it
/// is: no head start was asked for, so none is taken.
#[test]
fn an_on_close_alarm_ignores_the_forming_bar() {
    let mut alarm = SignalAlarm::new(AlarmParams::default());
    assert!(!alarm.wants_forming_check(progress(1999, 2000), 0));
    assert_eq!(alarm.on_forming(true, progress(1999, 2000), 0), None);
    assert_eq!(alarm.on_closed(true, 0), Some(AlarmEvent::Confirmed));
}

/// The noise guard: a mid-bar alarm is judged on every print, and one
/// sound per bar means one sound, however many prints agree.
#[test]
fn once_per_bar_sounds_once_however_many_prints_qualify() {
    let mut alarm = at_share_once_per_bar(70);
    assert_eq!(
        alarm.on_forming(true, progress(1400, 2000), 0),
        Some(AlarmEvent::Preview)
    );
    for print in 1401..1500 {
        assert_eq!(alarm.on_forming(true, progress(print, 2000), 0), None);
    }
    // The close confirms it, silently: this bar's sound is spent.
    assert_eq!(alarm.on_closed(true, 0), Some(AlarmEvent::ConfirmedQuietly));
    // The next bar starts with a fresh budget.
    assert_eq!(
        alarm.on_forming(true, progress(1400, 2000), 0),
        Some(AlarmEvent::Preview)
    );
}

/// The other repeat rule: seconds, counted across bars, on the caller's
/// own clock — the kernel reads none.
#[test]
fn a_cooldown_counts_the_callers_milliseconds_across_bars() {
    let mut alarm = SignalAlarm::new(AlarmParams {
        when: share(70),
        repeat: RepeatPolicy::Cooldown { millis: 30_000 },
    });
    assert_eq!(
        alarm.on_forming(true, progress(1400, 2000), 1_000),
        Some(AlarmEvent::Preview)
    );
    assert_eq!(alarm.on_forming(true, progress(1500, 2000), 20_000), None);
    // The bar closing does not reset a cooldown; that is the point of
    // having one that is not `OncePerBar`.
    assert_eq!(
        alarm.on_closed(true, 25_000),
        Some(AlarmEvent::ConfirmedQuietly)
    );
    assert_eq!(
        alarm.on_forming(true, progress(1400, 2000), 31_000),
        Some(AlarmEvent::Preview)
    );
}

/// The honesty rule: a bar that qualified at 70% and stopped qualifying
/// by its close is reported, and reported *silently* — the trader heard
/// the alarm already, and a second sound would announce an opportunity
/// rather than withdraw one.
#[test]
fn a_preview_that_does_not_hold_is_reported_and_makes_no_sound() {
    let mut alarm = at_share_once_per_bar(70);
    let preview = alarm
        .on_forming(true, progress(1400, 2000), 0)
        .expect("the gate is open and the bar qualifies");
    assert!(preview.sounds());
    assert!(preview.is_provisional());
    assert!(alarm.preview_outstanding());

    let faded = alarm
        .on_closed(false, 100)
        .expect("a preview that did not hold is reported");
    assert_eq!(faded, AlarmEvent::Faded);
    assert!(!faded.sounds());
    assert!(!faded.is_provisional());
    assert!(!alarm.preview_outstanding());
}

/// A bar nobody previewed and which does not qualify is simply not an
/// event: silence is not a report.
#[test]
fn an_ordinary_bar_reports_nothing() {
    let mut alarm = at_share_once_per_bar(70);
    assert_eq!(alarm.on_forming(false, progress(1800, 2000), 0), None);
    assert_eq!(alarm.on_closed(false, 0), None);
}

/// Only a fresh opportunity is heard; a confirmation of one already
/// heard, and a withdrawal, are shown.
#[test]
fn only_fresh_opportunities_make_a_sound() {
    assert!(AlarmEvent::Preview.sounds());
    assert!(AlarmEvent::Confirmed.sounds());
    assert!(!AlarmEvent::ConfirmedQuietly.sounds());
    assert!(!AlarmEvent::Faded.sounds());
    assert!(AlarmEvent::Preview.is_provisional());
    assert!(!AlarmEvent::Confirmed.is_provisional());
}

/// A hand-edited share outside `0..=1` is clamped rather than read as
/// "never" (or as "every print").
#[test]
fn an_out_of_range_share_is_clamped_not_obeyed() {
    assert_eq!(
        AlarmWhen::at_share(Decimal::new(35, 1)),
        AlarmWhen::AtShare {
            share: Decimal::ONE
        }
    );
    assert_eq!(
        AlarmWhen::at_share(Decimal::new(-5, 1)),
        AlarmWhen::AtShare {
            share: Decimal::ZERO
        }
    );
}

/// A rebuilt series takes the cooldown with it: time counted against a
/// tape that no longer exists is not time this alarm should wait out.
#[test]
fn a_reset_forgets_the_cooldown_and_the_outstanding_preview() {
    let mut alarm = SignalAlarm::new(AlarmParams {
        when: share(70),
        repeat: RepeatPolicy::Cooldown { millis: 30_000 },
    });
    assert_eq!(
        alarm.on_forming(true, progress(1400, 2000), 1_000),
        Some(AlarmEvent::Preview)
    );
    assert!(alarm.preview_outstanding());
    alarm.reset();
    assert!(!alarm.preview_outstanding());
    assert_eq!(
        alarm.on_forming(true, progress(1400, 2000), 2_000),
        Some(AlarmEvent::Preview),
        "the cooldown went with the series it was counted against"
    );
}

/// Each closed-bar repeat rule over six qualifying closes a second apart:
/// which ones sound.
#[test]
fn each_repeat_rule_picks_the_closes_that_sound() {
    let rows = [
        ("once per bar", RepeatPolicy::OncePerBar, [true; 6]),
        (
            "quiet for 2 bars",
            RepeatPolicy::QuietBars { bars: 2 },
            [true, false, false, true, false, false],
        ),
        (
            "quiet for 2 seconds",
            RepeatPolicy::Cooldown { millis: 2_000 },
            [true, false, true, false, true, false],
        ),
        (
            "only once",
            RepeatPolicy::Once,
            [true, false, false, false, false, false],
        ),
    ];
    for (name, repeat, expected) in rows {
        let mut alarm = SignalAlarm::new(AlarmParams {
            when: AlarmWhen::OnClose,
            repeat,
        });
        let sounded: Vec<bool> = (0..6)
            .map(|second| alarm.on_closed(true, second * 1_000) == Some(AlarmEvent::Confirmed))
            .collect();
        assert_eq!(sounded, expected, "{name}");
    }
}
