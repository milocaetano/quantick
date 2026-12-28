use super::*;
use quantick_strategy::presets::DEFAULT_ALARM_PLAY_SECS;

const CLOSED: usize = 50;
const CLOSE: f64 = 100.0;

#[test]
fn every_mode_names_its_instance_form_and_finish() {
    use StrategyDemoMode as M;
    let ended = Finish::EndAt { behind_bar: 48.0 };
    let popup = Finish::Popup {
        sound_picker: false,
    };
    // (mode, armed as, finish, alarm section on, alarm only)
    for (mode, armed_as, finish, alarm, alarm_only) in [
        (M::Armed, Some("demo BF"), Finish::Armed, false, false),
        (M::Popup, None, popup, false, false),
        (M::AlarmPopup, None, popup, true, false),
        (
            M::AlarmSounds,
            None,
            Finish::Popup { sound_picker: true },
            true,
            false,
        ),
        (M::EndedBadge, Some("demo BF"), ended, false, false),
        (
            M::PausedBadge,
            Some("demo BF"),
            Finish::OffSeries,
            false,
            false,
        ),
        (
            M::AlarmBadge,
            Some("demo alarm"),
            Finish::PreviewBadge,
            true,
            true,
        ),
    ] {
        let plan = plan(mode, CLOSED, Some(CLOSE)).expect("enough bars stage every mode");
        assert_eq!(plan.armed_as, armed_as, "{mode:?}");
        assert_eq!(plan.finish, finish, "{mode:?}");
        assert_eq!(plan.form.alarm, alarm, "{mode:?}");
        assert_eq!(plan.form.alarm_only, alarm_only, "{mode:?}");
        let starting = StoredPreset::starting_point(Side::Buy);
        if alarm {
            assert_eq!(
                (
                    plan.form.alarm_when.as_str(),
                    plan.form.alarm_repeat.as_str()
                ),
                ("share", "cooldown"),
                "{mode:?}"
            );
            assert_eq!(
                plan.form.alarm_play_secs,
                Some(DEFAULT_ALARM_PLAY_SECS),
                "{mode:?}"
            );
            assert!(
                AlertSound::in_category(SoundCategory::Standard)
                    .any(|clip| clip.token() == plan.form.alarm_sound),
                "{mode:?} picks a standard clip"
            );
        } else {
            assert_eq!(plan.form, starting, "{mode:?} keeps the starting point");
        }
    }
}

#[test]
fn the_region_spans_the_lookback_and_reaches_past_the_tape() {
    let plan = plan(StrategyDemoMode::Armed, CLOSED, Some(CLOSE)).unwrap();
    let mut asked = Vec::new();
    let points = plan.points(|slot| {
        asked.push(slot);
        Some(i64::try_from(slot).unwrap() * 1_000)
    });
    assert_eq!(
        points,
        [
            ChartPoint::at_time(
                9.0,
                CLOSE * (1.0 - DEMO_STRATEGY_BAND_FRACTION),
                Some(9_000)
            ),
            ChartPoint::at_time(
                49.0 + DEMO_STRATEGY_AHEAD_BARS,
                CLOSE * (1.0 + DEMO_STRATEGY_BAND_FRACTION),
                None
            ),
        ]
    );
    assert_eq!(asked, [9], "only the anchor on the tape names a time");
}

#[test]
fn too_few_closed_bars_or_no_close_keeps_the_hook_armed() {
    let short = DEMO_STRATEGY_MIN_SLOTS - 1;
    assert_eq!(plan(StrategyDemoMode::Armed, short, Some(CLOSE)), None);
    assert_eq!(plan(StrategyDemoMode::Armed, 0, Some(CLOSE)), None);
    assert_eq!(
        plan(StrategyDemoMode::Armed, DEMO_STRATEGY_MIN_SLOTS, None),
        None
    );
    let shortest = plan(
        StrategyDemoMode::Armed,
        DEMO_STRATEGY_MIN_SLOTS,
        Some(CLOSE),
    )
    .unwrap();
    let [left, _] = shortest.points(|_| None);
    assert_eq!(left.bar, 0.0, "a short tape clamps the left edge to slot 0");
}
